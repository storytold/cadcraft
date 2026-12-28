//! Layouts, paper-space viewports, page setup and plotting: LAYOUT (new/template/delete/rename/copy/saveas),
//! MVIEW / VPORTS, viewport scale/lock/layer settings, PAGESETUP / -PAGESETUP, PLOT / -PLOT and
//! EXPORTPDF.
//!
//! Plotting goes through the host's [`super::file::IoHooks::plot`] hook so the engine stays
//! I/O-agnostic.

use cadcraft_doc::{Drawing, Entity, EntityKind, EntityStore, Handle, Layout, PageSetup, Space, Viewport};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::file::{base64_encode, io};
use super::{CommandSpec, bad, bool_or, find_command, point_param, point_value, str_param, targets};

use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use viewports::MviewM;

pub(super) mod areas;
mod plot_prompts;
mod plotstyle;
pub(crate) use plotstyle::keep_used_folder_copies;
mod new_viewport;
mod prompts;
mod viewports;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("layout", "Layout", run_layout)
            .alias(&["lo"])
            .params("{option: new|template|copy|delete|rename|saveas|set|list, name?, to?, path? (saveas, template), layouts? (template)} (typed LAYOUT / -LAYOUT: option prompts)")
            .interactive(|_| Ok(Box::new(prompts::LayoutM::default()))),
        CommandSpec::new("layout.new", "New Layout", run_new)
            .menu(&["Insert", "Layout", "New Layout"])
            .params("{name?, viewport?: bool (default true), window?: [[x1,y1],[x2,y2]] (the model area the viewport shows; default the model extents), adapt?: bool (with window: the viewport takes the window's proportion instead of the printable area's)} → {name, viewport} (typed: asks the name only; LAYOUT.NEWAREA also asks the area)")
            .interactive(|_| Ok(Box::new(NewLayoutM))),
        CommandSpec::new("layout.newarea", "New Layout from Area...", run_new)
            .menu(&["Insert", "Layout", "New Layout from Area..."])
            .params("{name?, viewport?: bool (default true), window?: [[x1,y1],[x2,y2]] (the model area the viewport shows; default the model extents), adapt?: bool (with window: the viewport takes the window's proportion instead of the printable area's)} → {name, viewport} (typed: asks the name, then the area)")
            .interactive(|_| Ok(Box::new(NewLayoutAreaM::default()))),
        CommandSpec::new("layout.template", "Layout from Template...", template::run_template)
            .menu(&["Insert", "Layout", "Layout from Template..."])
            .params("{path: .dwt, .dwg or .dxf (no extension: .dwt) | data: base64 + name?, layouts?: [names] | \"names and wildcards, separated by commas\" (default: all), list?: bool (report the file's layouts, add none)} → {file, layouts: [{name, from}], clearedReferences, notes: [text]}; with list → {file, layouts: [{name, as (the name it would get), paper, width, height (mm), landscape, viewports, objects}]} (typed: asks the file, then the layouts)")
            .interactive(|_| Ok(Box::new(prompts::LayoutM::from_template()))),
        CommandSpec::new("layout.areas", "Layout Areas", areas::run_areas)
            .params("→ [{layout, tabOrder, handle, window: [[x1,y1],[x2,y2]] (the model area the viewport shows), on, locked, clipped (an object clips the viewport: it keeps its shape)}]")
            .noundo(),
        CommandSpec::new("layout.setarea", "Set Layout Area", areas::run_setarea)
            .params("{handle: viewport (or layout: a layout name, its first viewport; with window, a layout that has none gets one), window?: [[x1,y1],[x2,y2]] (shows exactly that area, in any proportion: the viewport takes its shape), center?: [x,y], height?} (without window: the model area it shows, keeping the viewport's shape) → {layout, handle, center, height}"),
        CommandSpec::new("layout.delete", "Delete Layout", run_delete).params("{name}"),
        CommandSpec::new("layout.rename", "Rename Layout", run_rename).params("{from?: current layout, to}"),
        CommandSpec::new("layout.copy", "Copy Layout", run_copy).params("{from, to?}"),
        CommandSpec::new("layout.list", "List Layouts", run_list).params("→ [{name, tabOrder, page, viewports}]").noundo(),
        CommandSpec::new("layout.saveas", "Save Layout as Template", saveas::run_saveas)
            .params("{name?: layout (default: the current layout, else the first tab), path: .dwt (or .dwg, .dxf; no extension adds .dwt)} → {name, path, bytes, notSaved?, warnings?}")
            .noundo(),
        CommandSpec::new("mview", "Viewports", run_mview)
            .alias(&["mv"])
            .params(
                "{option?: fit|polygonal|object|on|off|lock|new|restore, p1?, p2? (default: printable area), count?: 1-4, arrangement?: vertical|horizontal|left|right|above|below, points?: [[x,y]…] + bulges? (polygonal), object? (closed object to clip by), handles? + locked? (on/off/lock), name? (restore: a model space viewport configuration, default *Active; its viewports fill p1-p2 or the printable area), layout?} | {option: new, window: [[x1,y1],[x2,y2]] (the model area to show), scale?: paper units per model unit | \"1:50\" | a name from the scale list (default: the largest listed at which the area fits in the printable area, or 1:200, 1:500… when none does), at?: [x,y] the viewport's center (default: the middle of the printable area), locked?: bool (default true), layout?} → {viewports, scale, scaleName, width, height, locked, onSheet (all of it is in the printable area)}",
            )
            .interactive(|_| Ok(Box::new(MviewM::new(1, true)))),
        CommandSpec::new("mview.polygonal", "Polygonal Viewport", |s, p| run_mview(s, &viewports::with(p.clone(), "option", json!("polygonal"))))
            .menu(&["View", "Viewports", "Polygonal Viewport"])
            .params("{points: [[x,y]…] (at least three), bulges?, layout?}")
            .interactive(|_| Ok(Box::new(MviewM::polygonal()))),
        CommandSpec::new("vpclip", "Clip Viewport", viewports::run_vpclip)
            .menu(&["Modify", "Clip", "Viewport"])
            .params("{handle?: viewport (default: selected or active), object?: closed object | points?: [[x,y]…] + bulges?, delete?: bool, layout?}")
            .interactive(|_| Ok(Box::new(viewports::VpclipM::default()))),
        CommandSpec::new("vports", "New Viewports...", run_mview)
            .menu(&["View", "Viewports", "New Viewports..."])
            .params("{count?: 1-4, arrangement?, p1?, p2?, layout?} (typed in the Model tab: tiled viewports; their JSON form is -vports)")
            .interactive(|s| Ok(super::view::model_vports(s, None).unwrap_or_else(|| Box::new(MviewM::new(1, true))))),
        CommandSpec::new("vports.1", "1 Viewport", |s, p| run_mview_n(s, p, 1))
            .menu(&["View", "Viewports", "1 Viewport"])
            .params("{p1?, p2?, layout?}")
            .interactive(|s| Ok(super::view::model_vports(s, Some(1)).unwrap_or_else(|| Box::new(MviewM::new(1, false))))),
        CommandSpec::new("vports.2", "2 Viewports", |s, p| run_mview_n(s, p, 2))
            .menu(&["View", "Viewports", "2 Viewports"])
            .params("{p1?, p2?, arrangement?: vertical|horizontal, layout?}")
            .interactive(|s| Ok(super::view::model_vports(s, Some(2)).unwrap_or_else(|| Box::new(MviewM::new(2, false))))),
        CommandSpec::new("vports.3", "3 Viewports", |s, p| run_mview_n(s, p, 3))
            .menu(&["View", "Viewports", "3 Viewports"])
            .params("{p1?, p2?, arrangement?: right|left|above|below|vertical|horizontal, layout?}")
            .interactive(|s| Ok(super::view::model_vports(s, Some(3)).unwrap_or_else(|| Box::new(MviewM::new(3, false))))),
        CommandSpec::new("vports.4", "4 Viewports", |s, p| run_mview_n(s, p, 4))
            .menu(&["View", "Viewports", "4 Viewports"])
            .params("{p1?, p2?, layout?}")
            .interactive(|s| Ok(super::view::model_vports(s, Some(4)).unwrap_or_else(|| Box::new(MviewM::new(4, false))))),
        CommandSpec::new("viewport.set", "Viewport Properties", run_viewport_set).params(
            "{handle? (default: selected viewports), scale?: paper units per model unit | \"1:50\", viewHeight?, center?: [x,y], locked?, freeze?: [layer], thaw?: [layer], colors?: {layer: color | null}}",
        ),
        CommandSpec::new("vplayer", "Viewport Layer Freeze", run_viewport_set)
            .params("{handle?, freeze?: [layer], thaw?: [layer], colors?: {layer: color (\"red\" | 1..255 | \"r,g,b\") | null to clear}} (typed: option prompts)")
            .interactive(|_| Ok(Box::new(vplayer::VplayerM::default()))),
        CommandSpec::new("pagesetup", "Page Setup Manager...", run_pagesetup)
            .menu(&["File", "Page Setup Manager..."])
            .params(
                "{layout?: current | layouts?: [names] | \"all\" (the same changes to each, in one step), device?: plotter name (PLOTTERMANAGER) | \"None\", paper?: the device's paper | \"A4\"|\"A3\"|\"Letter\"|\"ANSI B\"|\"B4 (JIS)\"|\"Japanese Postcard\"|…, width?, height? (mm), landscape?, paperUnits?: \"mm\"|\"inches\" (one paper-space unit on the layout), margins?: [l,b,r,t] mm, lineweights?, plotArea?: layout|extents|window|display, window?: [[x1,y1],[x2,y2]], scale?, scaleToFit?, center?, plotOffset?: [x,y] mm (Layout: from the sheet corner regardless of center in PDF/PNG and preview; Window or Extents: from the printable corner when center is false; each within the plot offset limit), plotStyleTable?: \"monochrome.ctb\"|\"grayscale.ctb\"|\"default.ctb\"|\"None\"|…, displayPlotStyles?: bool, plotTransparency?: bool}; layout \"Model\" keeps only plotStyleTable",
            ),
        // PLOT and EXPORTPDF are undoable for what a plot keeps in the drawing (a folder table's
        // copy, Model's table); a plot that changes nothing leaves no undo step.
        CommandSpec::new("plot", "Print...", |s, p| run_plot(s, &super::plotters::plot_options(s, p, "plot")?, "plot"))
            .menu(&["File", "Print..."])
            .key("Cmd+P")
            .alias(&["print"])
            .params("{path? (else returns base64 `data`), layout?: current|\"Model\", device?: \"CADCraft PDF\"|\"CADCraft PNG\"|\"CADCraft SVG\" | a plotter from PLOTTERMANAGER | a system printer (named here and with no `path`: then printed, `copies`?: 1..999, one sheet, and the reply is the `job`; a layout's printer, or a `path`, writes the PDF) | \"None\" (default: a layout's page setup device; Model, or \"None\": no device, PDF; a device sets the output format and the papers), paper?: the device's paper (default: a layout keeps its page setup's; Model takes the device's default), width?, height?: a sheet of that size in mm instead of a paper (both, up to 5080), margins?: [left, bottom, right, top] mm on the sheet as it lies, landscape?, fit?: bool, scale?: number | \"1:50\", center?: bool (default true on Model; a layout's saved window or extents take its saved centring), offset?: [x,y] mm (each within ±100000; used when center is false, and on a layout's saved window or extents also when center is not given; ignored for whole sheets (Layout uses saved plotOffset in PDF/PNG only), including SVG plots of saved extents; on Model give center:false with it), lineweights?: bool, plotTransparency?: bool (default: the page setup's; PLOTTRANSPARENCYOVERRIDE 0/2 overrides it), plotArea?: layout|extents|window|display (a layout) | extents|display|limits|window (Model), window?: [[x1,y1],[x2,y2]], twist?: degrees (with window, as PLOTWINDOW returns the two: the twist of the view the window was picked in; the window is square to that view and the plot is turned with it alone, whatever view is current; plotArea may then be left out; default: the corners as given, turned with the current view), background?: white|transparent (SVG only; page background only, opaque entities such as WIPEOUT still paint as before; default white), previewOf?: \"svg\" (with output png, a layout only: the image shows the sheet as an SVG plot of it has it)} (typed or from the menu: the Plot dialog)"),
        CommandSpec::new("-pagesetup", "Page Setup Manager...", run_pagesetup)
            .params("as PAGESETUP (typed: asks the layout, then each page setup option in turn, and stores the answers)")
            .interactive(|_| Ok(Box::new(plot_prompts::PlotM::page_setup()))),
        CommandSpec::new("-plot", "Print...", |s, p| run_plot(s, &super::plotters::plot_options(s, p, "plot")?, "plot"))
            .params("as PLOT (typed: asks for a detailed configuration or not, the plot options, the output file, whether to save them to the page setup, then plots)")
            .interactive(|_| Ok(Box::new(plot_prompts::PlotM::plot()))),
        CommandSpec::new("exportpdf", "Export to PDF...", |s, p| run_plot(s, &super::plotters::plot_options(s, p, "exportpdf")?, "exportpdf"))
            .menu(&["File", "Export to PDF..."])
            .params("{path? (else returns base64 `data`), layout?, device? (its papers; the output stays PDF), paper?, width?, height?, margins?, landscape?, fit?, scale?, center?: bool (default true on Model; a layout's saved window or extents take its saved centring), offset?: [x,y] mm (each within ±100000; used when center is false, and on a layout's saved window or extents also when center is not given; ignored for whole sheets (Layout uses saved plotOffset in PDF/PNG only), including SVG plots of saved extents; on Model give center:false with it), lineweights?, plotTransparency?, plotArea?, window?, twist?} (as PLOT)"),
        CommandSpec::new("mspace", "Model Space (in viewport)", run_mspace)
            .alias(&["ms"])
            .params("{handle?: viewport, at?: [x,y] paper point inside a viewport} (default: the last active or first viewport)")
            .noundo(),
        CommandSpec::new("pspace", "Paper Space", run_pspace).alias(&["ps"]).noundo(),
    ]
    .into_iter()
    .chain(plotstyle::specs())
    .chain(super::plotters::specs())
    .collect()
}

// ---------- model space through viewports ----------

fn layout_viewports(s: &Session) -> Result<Vec<(Handle, Viewport)>> {
    let sp = s.layout_space();
    if sp == Space::Model {
        return Err(bad("mspace", "** Command not allowed in Model Tab **"));
    }
    Ok(space_viewports(s.doc()?, &sp))
}

fn try_layout_viewports(s: &Session) -> Option<Vec<(Handle, Viewport)>> {
    let sp = s.layout_space();
    if sp == Space::Model {
        return None;
    }
    Some(space_viewports(s.try_doc()?, &sp))
}

/// The height, on the sheet and of the view, above which `mspace` enters a viewport.
pub(crate) const MIN_VIEW: f64 = 1e-12;

fn space_viewports(d: &cadcraft_doc::Drawing, sp: &Space) -> Vec<(Handle, Viewport)> {
    d.space(sp)
        .map(|st| {
            st.iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Viewport(v) if v.id != 1 && v.on && v.height > MIN_VIEW && v.view_height > MIN_VIEW => Some((e.handle, v.clone())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Session {
    /// The viewport of the layout shown that MSPACE's `at` means: the topmost one under a point of
    /// the sheet. MSPACE can still refuse it, when it shows the model from below.
    pub fn viewport_at(&self, at: Vec2) -> Option<Handle> {
        viewports::viewport_at(self, at)
    }
}

fn run_mspace(s: &mut Session, p: &Value) -> Result<Value> {
    let vps = layout_viewports(s)?;
    let at = p.get("at").and_then(|v| Some(Vec2::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?)));
    let want = p.get("handle").and_then(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle)));
    let pick = if let Some(h) = want {
        vps.iter().find(|(x, _)| *x == h).map(|(h, _)| *h).ok_or_else(|| bad("mspace", "`handle` is not a viewport in this layout"))?
    } else if let Some(a) = at {
        viewports::viewport_at(s, a).ok_or_else(|| bad("mspace", "no viewport at that point"))?
    } else {
        let last = s.state()?.mspace;
        // One seen from below only when there is no other, to say why it can't be entered.
        let open = || vps.iter().filter(|(_, v)| !v.from_below);
        match open().find(|(h, _)| Some(*h) == last).or_else(|| open().next()).or(vps.first()).map(|(h, _)| *h) {
            Some(h) => h,
            None => return Err(bad("mspace", "There are no active model space viewports.")),
        }
    };
    if vps.iter().any(|(h, v)| *h == pick && v.from_below) {
        return Err(crate::EngineError::Other("This viewport shows the model from below. Edit the model on the Model tab.".into()));
    }
    let st = s.state_mut()?;
    st.mspace = Some(pick);
    st.selection.clear();
    s.pending_window = None;
    s.space_switches = s.space_switches.wrapping_add(1);
    s.echo("MSPACE");
    Ok(json!({ "viewport": pick.hex() }))
}

fn run_pspace(s: &mut Session, _p: &Value) -> Result<Value> {
    if s.layout_space() == Space::Model {
        return Err(bad("pspace", "** Command not allowed in Model Tab **"));
    }
    let st = s.state_mut()?;
    st.mspace = None;
    st.selection.clear();
    s.pending_window = None;
    s.space_switches = s.space_switches.wrapping_add(1);
    Ok(json!({ "space": "paper" }))
}

// ---------- layouts ----------

/// Characters AutoCAD does not allow in layout names.
const BAD_CHARS: &[char] = &['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`'];

fn check_name(cmd: &str, d: &Drawing, name: &str, except: Option<&str>) -> Result<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(bad(cmd, "layout name is empty"));
    }
    if n.chars().count() > 255 {
        return Err(bad(cmd, "layout name is longer than 255 characters"));
    }
    if n.contains(BAD_CHARS) || n.chars().any(char::is_control) {
        return Err(bad(cmd, format!("invalid layout name `{n}`")));
    }
    if n.eq_ignore_ascii_case("model") {
        return Err(bad(cmd, "`Model` is reserved"));
    }
    if d.layouts.iter().any(|l| l.name.eq_ignore_ascii_case(n) && except.is_none_or(|e| !l.name.eq_ignore_ascii_case(e))) {
        return Err(bad(cmd, format!("layout `{n}` already exists")));
    }
    Ok(n.to_string())
}

fn layout_name(cmd: &str, d: &Drawing, name: &str) -> Result<String> {
    d.layout(name).map(|l| l.name.clone()).ok_or_else(|| bad(cmd, format!("no layout `{name}`")))
}

fn next_layout_name(d: &Drawing) -> String {
    (1..=10_000).map(|i| format!("Layout{i}")).find(|n| d.layout(n).is_none()).unwrap_or_else(|| "Layout".into())
}

/// The page setup new layouts get: ANSI A landscape (imperial) or ISO A4 landscape (metric).
fn default_page(d: &Drawing) -> PageSetup {
    let mut p = PageSetup::default();
    if cadcraft_render::paper::paper_unit_mm(d) == 1.0
        && let Some(a4) = cadcraft_render::paper_size("A4")
    {
        p.paper = a4.name.into();
        p.width_mm = a4.width_mm;
        p.height_mm = a4.height_mm;
    }
    p
}

/// LAYOUT.NEW from the menu or command line: asks for the name (Enter takes the next free one).
struct NewLayoutM;

impl Interactive for NewLayoutM {
    fn name(&self) -> &'static str {
        "LAYOUT"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let next = s.try_doc().map(next_layout_name).unwrap_or_else(|| "Layout1".into());
        Prompt::new("Enter name of new layout", Accept::TEXT).default(next)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let p = match i {
            Input::Text(t) if !t.trim().is_empty() => json!({ "name": t.trim() }),
            Input::Text(_) | Input::Enter => json!({}),
            _ => return Ok(Step::Continue),
        };
        // A taken or invalid name is an error: the session reports it and asks again.
        run_new(s, &p)?;
        Ok(Step::Done)
    }
}

/// LAYOUT.NEWAREA from the menu or command line: asks for the name (Enter takes the next free one),
/// then for the part of the model the new layout shows. The Model tab is shown for that, so it
/// can be zoomed and panned first; two corners pick the area (Enter takes the whole drawing). The
/// new layout is then shown, zoomed to that area.
#[derive(Default)]
struct NewLayoutAreaM {
    /// The checked name, once it has been asked.
    name: Option<String>,
    /// The first corner of the model area.
    first: Option<Vec2>,
    /// The tab the command started in, put back when it is cancelled.
    from: Option<Space>,
}

impl NewLayoutAreaM {
    /// Show tab `space` (`layout.set`).
    fn show(s: &mut Session, space: &Space) -> Result<()> {
        let set = find_command("layout.set").ok_or_else(|| crate::EngineError::UnknownCommand("layout.set".into()))?;
        (set.run)(s, &json!({ "name": space.tab_name() }))?;
        Ok(())
    }
}

impl Interactive for NewLayoutAreaM {
    fn name(&self) -> &'static str {
        "LAYOUT"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match (&self.name, self.first) {
            (None, _) => {
                let next = s.try_doc().map(next_layout_name).unwrap_or_else(|| "Layout1".into());
                Prompt::new("Enter name of new layout", Accept::TEXT).default(next)
            }
            (Some(_), None) => {
                Prompt::new("Specify first corner of the model area to show in the layout, or press ENTER for the whole drawing", Accept::POINT)
            }
            // A window's first corner: with ortho on, the opposite corner is not bent onto it.
            (Some(_), Some(a)) => Prompt::new("Specify opposite corner", Accept::POINT).corner(a),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(name) = self.name.clone() else {
            let name = match i {
                Input::Text(t) if !t.trim().is_empty() => t.trim().to_string(),
                Input::Text(_) | Input::Enter => next_layout_name(s.doc()?),
                _ => return Ok(Step::Continue),
            };
            // A taken or invalid name is an error: the session reports it and asks again.
            let name = check_name("layout.newarea", s.doc()?, &name, None)?;
            // The area is picked in the Model tab, where the drawing can be zoomed and panned.
            self.from = Some(s.layout_space());
            Self::show(s, &Space::Model)?;
            self.name = Some(name);
            return Ok(Step::Continue);
        };
        // The corners are model points. If another tab was shown meanwhile (a tab click, `layout.set`),
        // a point would be read in that space, so the command ends and leaves that choice alone.
        if s.layout_space() != Space::Model {
            self.from = None;
            return Ok(Step::Cancel);
        }
        let window = match (i, self.first) {
            (Input::Point(p), None) => {
                self.first = Some(p);
                return Ok(Step::Continue);
            }
            (Input::Point(p), Some(a)) => Some([a, p]),
            (Input::Enter, None) => None,
            _ => return Ok(Step::Continue),
        };
        let mut p = json!({ "name": name });
        if let (Some([a, b]), Some(o)) = (window, p.as_object_mut()) {
            o.insert("window".into(), json!([[a.x, a.y], [b.x, b.y]]));
        }
        // A window without width or height is an error, reported before any layout is added:
        // the session asks for the first corner again.
        self.first = None;
        run_new(s, &p)?;
        Self::show(s, &Space::Paper(name))?;
        Ok(Step::Done)
    }
    /// Puts back the tab the command started in.
    fn cancelled(&mut self, s: &mut Session) {
        // Only if the Model tab is still shown: a tab the user chose since is left alone.
        if let Some(from) = self.from.take()
            && s.layout_space() == Space::Model
            && let Err(e) = Self::show(s, &from)
        {
            s.echo(e.to_string());
        }
    }
    /// The rectangle following the cursor while the second corner is picked.
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        let Some(a) = self.first else { return Vec::new() };
        let corners = [a, Vec2::new(c.x, a.y), c, Vec2::new(a.x, c.y), a];
        corners
            .windows(2)
            .filter_map(|w| match w {
                [p, q] => Some(super::helpers::line(*p, *q)),
                _ => None,
            })
            .collect()
    }
}

/// The model-space window of command `who`, when it has one: `window: [[x1, y1], [x2, y2]]`, finite, with
/// a width and a height. LAYOUT.NEW and LAYOUT.SETAREA share these rules.
fn window_param(p: &Value, who: &str) -> Result<Option<Bounds2>> {
    let Some(raw) = p.get("window").filter(|w| !w.is_null()) else { return Ok(None) };
    let corners = raw.as_array();
    let a = corners.and_then(|c| c.first()).and_then(point_value);
    let b = corners.and_then(|c| c.get(1)).and_then(point_value);
    let (Some(a), Some(b)) = (a, b) else {
        return Err(bad(who, "`window` needs two corners: [[x1, y1], [x2, y2]]"));
    };
    let w = Bounds2::new(a, b);
    if w.min.is_finite() && w.max.is_finite() && w.width() > 1e-9 && w.height() > 1e-9 && w.width() < 1e12 && w.height() < 1e12 {
        Ok(Some(w))
    } else {
        Err(bad(who, "the window needs a width and a height"))
    }
}

/// LAYOUT.NEW from JSON: add a layout (with a viewport unless `viewport` is false), zoomed to
/// `window` when it has one and to the model extents otherwise.
fn run_new(s: &mut Session, p: &Value) -> Result<Value> {
    // Checked before anything is added, so a bad window leaves no layout behind.
    let window = window_param(p, "layout.new")?;
    // With `adapt` the viewport takes the window's proportion: refused before a layout is added if it can't.
    if bool_or(p, "adapt", false) && window.is_some_and(|w| !areas::proportion_ok(w)) {
        return Err(bad("layout.new", "the window is too long or too tall for a viewport to take its proportion"));
    }
    let d = s.doc()?;
    let name = match str_param(p, "name") {
        Some(n) => check_name("layout.new", d, n, None)?,
        None => next_layout_name(d),
    };
    let page = default_page(d);
    let order = d.layouts.iter().map(|l| l.tab_order).max().unwrap_or(0).saturating_add(1);
    // A refusal after the layout was added puts the drawing back as it was, and leaves no undo step.
    let keep = s.state()?.doc.clone();
    let made = add_layout(s, p, &name, page, order, window);
    if made.is_err() {
        s.state_mut()?.restore_drawing(keep);
    }
    made
}

/// The layout `name` of `run_new`, with its viewport unless `viewport` is false.
fn add_layout(s: &mut Session, p: &Value, name: &str, page: PageSetup, order: u32, window: Option<Bounds2>) -> Result<Value> {
    s.doc_mut()?.layouts.push(Layout { page, ..Layout::new(name, order) });
    let name = name.to_string();
    let mut vp = Value::Null;
    if bool_or(p, "viewport", true) {
        // AutoCAD behaviour: one viewport over the printable area, zoomed to the model extents,
        // or to the `window` when it has one.
        let space = Space::Paper(name.clone());
        let rect = printable(s, &name)?;
        if let Some(h) = add_viewports(s, &space, rect, 1, "")?.first() {
            if let Some(w) = window {
                if bool_or(p, "adapt", false) {
                    // The window can still be refused for the viewport's size: `run_new` then puts the drawing back.
                    areas::fit_viewport(s, *h, w)?;
                } else {
                    show_window(s, *h, w)?;
                }
            }
            vp = json!(h.hex());
        }
    }
    Ok(json!({ "name": name, "viewport": vp }))
}

/// Zoom viewport `h` to the model area `w`.
fn show_window(s: &mut Session, h: Handle, w: Bounds2) -> Result<()> {
    s.doc_mut()?.modify_entity(h, |e| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            (v.view_center, v.view_height) = fit_bounds(w, v.width, v.height);
        }
    })?;
    Ok(())
}

fn run_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("layout.delete", "`name` is required"))?;
    let name = layout_name("layout.delete", s.doc()?, name)?;
    if s.doc()?.layouts.len() <= 1 {
        return Err(bad("layout.delete", "a drawing must keep at least one layout"));
    }
    s.doc_mut()?.layouts.retain(|l| l.name != name);
    let gone = Space::Paper(name.clone());
    let st = s.state_mut()?;
    st.views.retain(|(sp, _)| sp != &gone);
    if st.space == gone {
        st.space = Space::Model;
        st.mspace = None;
        st.selection.clear();
    }
    s.touch();
    Ok(json!({ "deleted": name }))
}

fn run_rename(s: &mut Session, p: &Value) -> Result<Value> {
    let from = match (str_param(p, "from"), s.layout_space().layout()) {
        (Some(f), _) => f.to_string(),
        (None, Some(n)) => n.to_string(),
        (None, None) => return Err(bad("layout.rename", "`from` is required in the Model tab")),
    };
    let from = layout_name("layout.rename", s.doc()?, &from)?;
    let to = str_param(p, "to").ok_or_else(|| bad("layout.rename", "`to` is required"))?;
    let to = check_name("layout.rename", s.doc()?, to, Some(&from))?;
    let d = s.doc_mut()?;
    if let Some(l) = d.layouts.iter_mut().find(|l| l.name == from) {
        l.name = to.clone();
    }
    // Kept objects of other programs that link to the layout find it under its new name.
    cadcraft_doc::foreign::Foreign::rename_shared(&mut d.foreign, &["NOD/ACAD_LAYOUT"], &from, &to);
    if d.active_layout.as_ref().is_some_and(|a| a.eq_ignore_ascii_case(&from)) {
        d.active_layout = Some(to.clone());
    }
    let (old, new) = (Space::Paper(from.clone()), Space::Paper(to.clone()));
    let st = s.state_mut()?;
    for (sp, _) in st.views.iter_mut() {
        if *sp == old {
            *sp = new.clone();
        }
    }
    if st.space == old {
        st.space = new;
    }
    s.touch();
    Ok(json!({ "from": from, "to": to }))
}

fn run_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let from = str_param(p, "from").ok_or_else(|| bad("layout.copy", "`from` is required"))?;
    let from = layout_name("layout.copy", s.doc()?, from)?;
    let to = match str_param(p, "to") {
        Some(t) => check_name("layout.copy", s.doc()?, t, None)?,
        None => {
            let d = s.doc()?;
            (2..=10_000).map(|i| format!("{from} ({i})")).find(|n| d.layout(n).is_none()).ok_or_else(|| bad("layout.copy", "no free name"))?
        }
    };
    let d = s.doc_mut()?;
    let Some(src) = d.layouts.iter().find(|l| l.name == from).cloned() else { return Err(bad("layout.copy", "no such layout")) };
    let order = d.layouts.iter().map(|l| l.tab_order).max().unwrap_or(0).saturating_add(1);
    let copies: std::collections::HashMap<Handle, Handle> = src.entities.iter().map(|e| (e.handle, d.new_handle())).collect();
    let mut store = EntityStore::new();
    for e in src.entities.iter() {
        let Some(&handle) = copies.get(&e.handle) else { continue };
        let mut copy = Entity { handle, ..Entity::clone(e) };
        super::blocks::roomtag::cut(&mut copy);
        // A clipped viewport takes the copy of its boundary, not the one left on the source layout.
        if let EntityKind::Viewport(v) = &mut copy.kind {
            v.clip = v.clip.map(|c| copies.get(&c).copied().unwrap_or(c));
        }
        // An associative hatch follows the copy of its boundary.
        if let EntityKind::Hatch(h) = &mut copy.kind {
            for src in h.loops.iter_mut().flat_map(|l| &mut l.sources) {
                *src = copies.get(src).copied().unwrap_or(*src);
            }
        }
        store.push(copy);
    }
    d.layouts.push(Layout {
        name: to.clone(),
        tab_order: order,
        page: src.page,
        entities: store,
        view: src.view,
        ucs: src.ucs,
        ucs_previous: Vec::new(),
        limits: src.limits,
        flags: src.flags,
        block_name: None,
    });
    // The labels of the copy follow the copies of their outlines.
    super::blocks::roomtag::relink(d, &copies.into_iter().collect::<Vec<_>>());
    Ok(json!({ "name": to }))
}

fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let mut ls: Vec<&Layout> = d.layouts.iter().collect();
    ls.sort_by_key(|l| l.tab_order);
    let current = s.layout_space();
    Ok(Value::Array(
        ls.iter()
            .map(|l| {
                json!({
                    "name": l.name,
                    "tabOrder": l.tab_order,
                    "current": current == Space::Paper(l.name.clone()),
                    "page": serde_json::to_value(&l.page).unwrap_or(Value::Null),
                    "viewports": l.entities.iter().filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1)).map(|e| e.handle.hex()).collect::<Vec<_>>(),
                })
            })
            .collect(),
    ))
}

/// LAYOUT SAveas: a layout written as a drawing template.
mod saveas;
/// LAYOUT Template: layouts added from a template or drawing file.
mod template;

/// `-LAYOUT`-style dispatcher.
fn run_layout(s: &mut Session, p: &Value) -> Result<Value> {
    let opt = str_param(p, "option").unwrap_or("list").to_ascii_lowercase();
    match opt.as_str() {
        "new" | "n" => run_new(s, p),
        "copy" | "c" => {
            let mut q = p.clone();
            if q.get("from").is_none()
                && let (Some(n), Some(o)) = (p.get("name").cloned(), q.as_object_mut())
            {
                o.insert("from".into(), n);
            }
            run_copy(s, &q)
        }
        "delete" | "d" => run_delete(s, p),
        "rename" | "r" => {
            let mut q = p.clone();
            if q.get("from").is_none()
                && let (Some(n), Some(o)) = (p.get("name").cloned(), q.as_object_mut())
            {
                o.insert("from".into(), n);
            }
            run_rename(s, &q)
        }
        "set" | "s" => {
            let set = find_command("layout.set").ok_or_else(|| bad("layout", "layout.set is missing"))?;
            (set.run)(s, p)
        }
        "saveas" | "sa" => saveas::run_saveas(s, p),
        "template" | "t" => template::run_template(s, p),
        "list" | "?" => run_list(s, p),
        _ => Err(bad("layout", "option must be new, template, copy, delete, rename, saveas, set or list")),
    }
}

// ---------- viewports ----------

/// The printable area of a layout, in paper units.
fn printable(s: &Session, layout: &str) -> Result<Bounds2> {
    cadcraft_render::sheet(s.doc()?, layout).map(|sh| sh.printable).ok_or_else(|| bad("mview", format!("no layout `{layout}`")))
}

/// The layout a viewport command acts on: `layout` param or the current layout.
fn target_layout(s: &Session, cmd: &str, p: &Value) -> Result<Space> {
    if let Some(why) = super::blocks::bedit::refused_layout_edit_in_editor(s) {
        return Err(crate::EngineError::Disabled(cmd.into(), why));
    }
    if let Some(n) = str_param(p, "layout") {
        return Ok(Space::Paper(layout_name(cmd, s.doc()?, n)?));
    }
    match s.layout_space() {
        Space::Model => Err(bad(cmd, "** Command not allowed in Model Tab ** (switch to a layout or pass `layout`)")),
        sp => Ok(sp),
    }
}

/// Split a rectangle into `count` viewport rectangles (AutoCAD's VPORTS arrangements).
fn split(r: Bounds2, count: usize, arrangement: &str) -> Vec<Bounds2> {
    let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
    let xm = (x0 + x1) / 2.0;
    let ym = (y0 + y1) / 2.0;
    let b = |a: f64, b: f64, c: f64, d: f64| Bounds2::new(Vec2::new(a, b), Vec2::new(c, d));
    let a = arrangement.to_ascii_lowercase();
    match count {
        2 if a.starts_with('h') => vec![b(x0, ym, x1, y1), b(x0, y0, x1, ym)],
        2 => vec![b(x0, y0, xm, y1), b(xm, y0, x1, y1)],
        3 => {
            let (t1, t2) = (x0 + (x1 - x0) / 3.0, x0 + 2.0 * (x1 - x0) / 3.0);
            let (u1, u2) = (y0 + (y1 - y0) / 3.0, y0 + 2.0 * (y1 - y0) / 3.0);
            match a.as_str() {
                "left" | "l" => vec![b(x0, y0, xm, y1), b(xm, ym, x1, y1), b(xm, y0, x1, ym)],
                "above" | "a" => vec![b(x0, ym, x1, y1), b(x0, y0, xm, ym), b(xm, y0, x1, ym)],
                "below" | "b" => vec![b(x0, y0, x1, ym), b(x0, ym, xm, y1), b(xm, ym, x1, y1)],
                "vertical" | "v" => vec![b(x0, y0, t1, y1), b(t1, y0, t2, y1), b(t2, y0, x1, y1)],
                "horizontal" | "h" => vec![b(x0, u2, x1, y1), b(x0, u1, x1, u2), b(x0, y0, x1, u1)],
                // Right (the default): two stacked on the left, the large one on the right.
                _ => vec![b(x0, ym, xm, y1), b(x0, y0, xm, ym), b(xm, y0, x1, y1)],
            }
        }
        4 => vec![b(x0, ym, xm, y1), b(xm, ym, x1, y1), b(x0, y0, xm, ym), b(xm, y0, x1, ym)],
        _ => vec![r],
    }
}

/// View height that shows `ext` in a viewport of the given size (zoom extents).
fn fit_view(d: &Drawing, w: f64, h: f64) -> (Vec2, f64) {
    let mut ext = d.extents(&Space::Model);
    if ext.is_empty() {
        let lo = d.header.point("LIMMIN").map(|p| p.xy()).unwrap_or(Vec2::ZERO);
        let hi = d.header.point("LIMMAX").map(|p| p.xy()).unwrap_or(Vec2::new(12.0, 9.0));
        ext = Bounds2::new(lo, hi);
    }
    fit_bounds(ext, w, h)
}

/// The view centre and height that show the model area `ext` in a viewport of size `w` × `h`.
fn fit_bounds(ext: Bounds2, w: f64, h: f64) -> (Vec2, f64) {
    let aspect = (w / h.max(1e-12)).max(1e-12);
    let vh = (ext.height().max(ext.width() / aspect) * 1.02).max(1e-9);
    let c = ext.center();
    if vh.is_finite() && c.is_finite() { (c, vh) } else { (Vec2::ZERO, 1.0) }
}

/// Add `count` viewports tiling `rect` in a layout, each zoomed to the model extents.
fn add_viewports(s: &mut Session, space: &Space, rect: Bounds2, count: usize, arrangement: &str) -> Result<Vec<Handle>> {
    if !(1..=4).contains(&count) {
        return Err(bad("mview", "count must be 1, 2, 3 or 4"));
    }
    if rect.is_empty() || !rect.min.is_finite() || !rect.max.is_finite() || rect.width() < 1e-6 || rect.height() < 1e-6 {
        return Err(bad("mview", "the viewport has no area"));
    }
    if rect.width() > 1e7 || rect.height() > 1e7 {
        return Err(bad("mview", "the viewport is too large"));
    }
    let common = s.current_common();
    let d = s.doc_mut()?;
    let mut out = Vec::new();
    for r in split(rect, count, arrangement) {
        let id = viewports::next_viewport_id(d);
        let vp = viewports::new_viewport(d, r, id);
        out.push(d.add(space, common.clone(), EntityKind::Viewport(vp))?);
    }
    Ok(out)
}

fn mview(s: &mut Session, p: &Value, count: usize, cmd: &str) -> Result<Value> {
    if cmd == "vports" && s.layout_space() == Space::Model && p.get("layout").is_none() {
        // View > Viewports > n in the Model tab: tiled viewports.
        return super::view::tile_model(s, p, count);
    }
    let space = target_layout(s, cmd, p)?;
    let Space::Paper(name) = &space else { return Err(bad(cmd, "not a layout")) };
    let rect = match (point_param(p, "p1"), point_param(p, "p2")) {
        (Some(a), Some(b)) => Bounds2::new(a, b),
        _ => printable(s, name)?,
    };
    let arrangement = str_param(p, "arrangement").unwrap_or("");
    let hs = add_viewports(s, &space, rect, count, arrangement)?;
    Ok(json!({ "viewports": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

fn run_mview(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(r) = viewports::mview_option(s, p) {
        return r;
    }
    let count = match p.get("count") {
        None | Some(Value::Null) => 1,
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("mview", "count must be 1, 2, 3 or 4"))?,
    };
    mview(s, p, count, "mview")
}

fn run_mview_n(s: &mut Session, p: &Value, n: usize) -> Result<Value> {
    mview(s, p, n, "vports")
}

/// A plot scale: a number (paper units per model unit) or `"a:b"` / `"a/b"`.
pub(crate) fn parse_scale(v: &Value) -> Option<f64> {
    let s = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(t) => {
            let t = t.trim();
            match t.split_once([':', '/']) {
                Some((a, b)) => {
                    let a: f64 = a.trim().parse().ok()?;
                    let b: f64 = b.trim().parse().ok()?;
                    // Both sides positive: `-1:-50` is no scale.
                    (a > 0.0 && b > 0.0).then_some(a / b)
                }
                None => t.trim_end_matches(['x', 'X']).parse().ok(),
            }
        }
        _ => None,
    }?;
    (s.is_finite() && s > 0.0).then_some(s)
}

/// The view height that shows the model in `v` at `scale` paper units per model unit; `None`
/// when the viewport's height gives no usable view at that scale.
pub(crate) fn view_height_at(v: &Viewport, scale: f64) -> Option<f64> {
    Some(v.height / scale).filter(|vh| vh.is_finite() && *vh > 0.0)
}

fn layer_list(p: &Value, key: &str) -> Vec<String> {
    match p.get(key) {
        Some(Value::String(s)) => s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).take(10_000).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).take(10_000).collect(),
        _ => Vec::new(),
    }
}

fn viewport_json(h: Handle, v: &Viewport) -> Value {
    json!({
        "handle": h.hex(),
        "id": v.id,
        "center": [v.center.x, v.center.y],
        "width": v.width,
        "height": v.height,
        "viewCenter": [v.view_center.x, v.view_center.y],
        "viewHeight": v.view_height,
        "twist": v.view_twist().to_degrees(),
        "fromBelow": v.from_below,
        "scale": if v.view_height > 0.0 { v.height / v.view_height } else { 0.0 },
        "locked": v.locked,
        "on": v.on,
        "clip": v.clip.map(|h| h.hex()),
        "frozenLayers": v.frozen_layers,
        "layerColors": v.layer_colors.iter().map(|(l, c)| json!({ "layer": l, "color": c.name() })).collect::<Vec<_>>(),
    })
}

/// VPLAYER's command-line prompts.
mod vplayer;

fn run_viewport_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "viewport.set";
    let d = s.doc()?;
    let mut hs: Vec<Handle> =
        targets(s, p)?.into_iter().filter(|h| d.entity(*h).is_some_and(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1))).collect();
    // Inside a viewport (MSPACE) the active viewport is the default.
    if hs.is_empty()
        && p.get("handle").is_none()
        && p.get("handles").is_none()
        && let Some((h, _)) = s.state()?.active_viewport()
    {
        hs.push(h);
    }
    if hs.is_empty() {
        return Err(bad(cmd, "no viewport given (pass `handle` or select a viewport)"));
    }
    let scale = match p.get("scale") {
        Some(v) => Some(parse_scale(v).ok_or_else(|| bad(cmd, "`scale` must be a positive number or \"a:b\""))?),
        None => None,
    };
    let view_height = match p.get("viewHeight") {
        Some(v) => Some(v.as_f64().filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| bad(cmd, "`viewHeight` must be positive"))?),
        None => None,
    };
    let center = match p.get("center") {
        Some(v) => Some(point_value(v).ok_or_else(|| bad(cmd, "`center` must be [x, y]"))?),
        None => None,
    };
    let locked = p.get("locked").and_then(Value::as_bool);
    let freeze = layer_list(p, "freeze");
    let thaw = layer_list(p, "thaw");
    // Per-viewport layer colours: {layer: colour} (null clears the override).
    let mut colors: Vec<(String, Option<cadcraft_color::Color>)> = Vec::new();
    if let Some(m) = p.get("colors").and_then(Value::as_object) {
        for (layer, c) in m.iter().take(10_000) {
            let col = match c {
                Value::Null => None,
                Value::String(t) => Some(cadcraft_color::Color::parse(t).ok_or_else(|| bad(cmd, format!("bad colour for `{layer}`")))?),
                Value::Number(n) => Some(
                    n.as_u64()
                        .and_then(|i| u8::try_from(i).ok())
                        .filter(|i| *i > 0)
                        .map(cadcraft_color::Color::Index)
                        .ok_or_else(|| bad(cmd, "colour index 1..255"))?,
                ),
                _ => return Err(bad(cmd, "`colors` values are colours or null")),
            };
            if matches!(col, Some(cadcraft_color::Color::ByLayer | cadcraft_color::Color::ByBlock)) {
                return Err(bad(cmd, "a viewport layer colour must be an index or true colour"));
            }
            colors.push((layer.clone(), col));
        }
    }
    let changes_view = scale.is_some() || view_height.is_some() || center.is_some();
    let mut out = Vec::new();
    for h in hs {
        let Some(EntityKind::Viewport(cur)) = s.doc()?.entity(h).map(|e| e.kind.clone()) else { continue };
        if changes_view && cur.locked && locked != Some(false) {
            return Err(bad(cmd, format!("viewport {} is locked", h.hex())));
        }
        let mut v = cur;
        if let Some(vh) = scale.and_then(|sc| view_height_at(&v, sc)) {
            v.view_height = vh;
        }
        if let Some(vh) = view_height {
            v.view_height = vh;
        }
        if let Some(c) = center {
            v.view_center = c;
        }
        if let Some(l) = locked {
            v.locked = l;
        }
        for f in &freeze {
            if !v.frozen_layers.iter().any(|x| x.eq_ignore_ascii_case(f)) {
                v.frozen_layers.push(f.clone());
            }
        }
        v.frozen_layers.retain(|x| !thaw.iter().any(|t| t.eq_ignore_ascii_case(x)));
        for (layer, c) in &colors {
            v.layer_colors.retain(|(n, _)| !n.eq_ignore_ascii_case(layer));
            if let Some(c) = c {
                v.layer_colors.push((layer.clone(), *c));
            }
        }
        out.push(viewport_json(h, &v));
        s.doc_mut()?.modify_entity(h, |e| e.kind = EntityKind::Viewport(v)).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(Value::Array(out))
}

// ---------- page setup ----------

/// PAGESETUP. With `layouts` (a list of layout names, or "all") the same changes are applied to
/// each of those layouts, as one step: if any of them refuses a change, none is changed.
fn run_pagesetup(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pagesetup";
    let Some(list) = p.get("layouts").filter(|v| !v.is_null()) else { return pagesetup_one(s, p) };
    if p.get("layout").is_some() {
        return Err(bad(cmd, "pass `layout` or `layouts`, not both"));
    }
    let names: Vec<String> = match list {
        Value::String(a) if a.eq_ignore_ascii_case("all") => {
            let mut ls: Vec<&Layout> = s.doc()?.layouts.iter().collect();
            ls.sort_by_key(|l| l.tab_order);
            ls.iter().map(|l| l.name.clone()).collect()
        }
        Value::Array(a) => {
            let mut names = Vec::new();
            for n in a.iter().take(MAX_PLOT_SHEETS + 1) {
                let n = n.as_str().ok_or_else(|| bad(cmd, "`layouts` must be a list of layout names or \"all\""))?;
                let n = layout_name(cmd, s.doc()?, n)?;
                if !names.contains(&n) {
                    names.push(n);
                }
            }
            names
        }
        _ => return Err(bad(cmd, "`layouts` must be a list of layout names or \"all\"")),
    };
    if names.is_empty() || names.len() > MAX_PLOT_SHEETS {
        return Err(bad(cmd, format!("`layouts` needs between 1 and {MAX_PLOT_SHEETS} layouts")));
    }
    let before = s.state()?.doc.clone();
    let mut done = Vec::new();
    for n in &names {
        let mut one = p.clone();
        if let Some(o) = one.as_object_mut() {
            o.remove("layouts");
            o.insert("layout".into(), json!(n));
        }
        match pagesetup_one(s, &one) {
            Ok(r) => done.push(r),
            Err(e) => {
                s.state_mut()?.doc = before;
                return Err(e);
            }
        }
    }
    Ok(json!({ "layouts": done }))
}

/// PAGESETUP for one layout: the changes the options ask for, reported with the resulting page setup.
fn pagesetup_one(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pagesetup";
    let keys = [
        "device",
        "paper",
        "width",
        "height",
        "landscape",
        "paperUnits",
        "margins",
        "lineweights",
        "plotArea",
        "window",
        "scale",
        "scaleToFit",
        "center",
        "plotOffset",
        "plotStyleTable",
        "displayPlotStyles",
        "plotTransparency",
    ];
    let changes = keys.iter().any(|k| p.get(k).is_some());
    // Model keeps only its plot style table (the rest of its plot settings are chosen per plot).
    if str_param(p, "layout").is_some_and(|n| n.eq_ignore_ascii_case("model")) {
        if let Some(k) = keys.iter().find(|k| **k != "plotStyleTable" && p.get(**k).is_some()) {
            return Err(bad(cmd, format!("Model keeps only `plotStyleTable`; `{k}` is chosen for each plot")));
        }
        if let Some(v) = str_param(p, "plotStyleTable")
            && plotstyle::table_choice_changes(s.doc()?, v, true)
            && plotstyle::set_model_table(s.doc_mut()?, v)
        {
            s.touch();
        }
        let table = s.doc()?.model_page.as_ref().map(|m| m.plot_style_table.clone()).unwrap_or_default();
        return Ok(json!({ "layout": "Model", "page": { "plotStyleTable": table } }));
    }
    let name = match str_param(p, "layout") {
        Some(n) => Some(layout_name(cmd, s.doc()?, n)?),
        None => s.space().layout().map(str::to_string),
    };
    let Some(name) = name else {
        if changes {
            return Err(bad(cmd, "pass `layout` (Model keeps only its `plotStyleTable`, with `layout: \"Model\"`)"));
        }
        // Report every layout's page setup.
        let d = s.doc()?;
        return Ok(json!({
            "layouts": d.layouts.iter().map(|l| json!({"name": l.name, "page": serde_json::to_value(&l.page).unwrap_or(Value::Null)})).collect::<Vec<_>>(),
            "papers": cadcraft_render::PAPER_SIZES.iter().map(|p| p.name).collect::<Vec<_>>(),
            "plotStyleTables": cadcraft_doc::BUILTIN_PLOT_STYLE_TABLES,
            "devices": super::plotters::device_names(),
        }));
    };
    if changes && let Some(why) = super::blocks::bedit::refused_layout_edit_in_editor(s) {
        return Err(crate::EngineError::Disabled(cmd.into(), why));
    }
    let mut page = s.doc()?.layout(&name).map(|l| l.page.clone()).unwrap_or_default();
    // The standard size the layout had before this call, so that resubmitting it (the Plot
    // dialog's Apply to Layout always sends `paper`) keeps the layout's paper units.
    let old_paper = cadcraft_render::paper_size(&page.paper).map(|ps| ps.name);
    let turned = p.get("landscape").and_then(Value::as_bool).filter(|l| *l != page.landscape);
    // The orientation first: a paper taken from a device turns its margins to the sheet the page
    // names when `page_device` copies them.
    if let Some(l) = turned {
        page.landscape = l;
    }
    // A plotter's own papers (with their printable areas) come first.
    let device_paper = super::plotters::page_device(cmd, p, &mut page)?;
    // A page that keeps its paper keeps its margins, and the margins are measured against the
    // sheet's axes: turning the orientation turns them too (#1266). Explicit margins are already
    // on the new sheet's axes.
    if turned.is_some() && !device_paper && p.get("margins").is_none() {
        page.margins_mm =
            if page.landscape { super::plotters::landscape_margins(page.margins_mm) } else { super::plotters::portrait_margins(page.margins_mm) };
    }
    if let Some(paper) = p.get("paper").filter(|_| !device_paper) {
        let n = paper.as_str().ok_or_else(|| bad(cmd, "`paper` must be a paper name"))?;
        let ps = cadcraft_render::paper_size(n).ok_or_else(|| {
            let known: Vec<&str> = cadcraft_render::PAPER_SIZES.iter().filter_map(|p| p.aliases.first().copied()).collect();
            bad(cmd, format!("unknown paper size `{n}` (known: {})", known.join(", ")))
        })?;
        page.paper = ps.name.into();
        page.width_mm = ps.width_mm;
        page.height_mm = ps.height_mm;
    }
    // The picked paper's own units become the layout's paper units: millimetres for a metric
    // paper, else the drawing's MEASUREMENT. Otherwise ISO A0 in a new (imperial) drawing's
    // layout is 33.11 x 46.81 units (#2836). This holds for a standard size from the page's
    // device's list too (the built-in devices list every standard size), and a device's own
    // paper that is not a standard size keeps the layout's units. Only a saved page setup changes
    // units; a one-off plot's `paper` keeps the layout's, so its objects stay the size they were
    // drawn. A custom `width` and `height` in the same call replace this paper below, and a
    // custom size keeps the layout's units, with `paper` or without it. The same paper the layout
    // already has keeps its units too, so an explicit choice survives it. An explicit
    // `paperUnits` in the same call wins (below).
    if p.get("paper").is_some()
        && p.get("width").is_none()
        && p.get("height").is_none()
        && let Some(ps) = cadcraft_render::paper_size(&page.paper)
        && old_paper != Some(ps.name)
    {
        page.paper_mm = (!ps.imperial).then_some(true);
    }
    let mm = |k: &str| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0 && *v <= 5080.0);
    match (mm("width"), mm("height")) {
        (Some(w), Some(h)) => super::plotters::set_custom_size(&mut page, w, h),
        (None, None) if p.get("width").is_none() && p.get("height").is_none() => {}
        _ => return Err(bad(cmd, "`width` and `height` (mm, 0-5080) are both required for a custom size")),
    }
    // Paper units: what one paper-space unit is on this layout, whatever the paper's own family
    // (an ARCH D sheet can be drawn in millimetres, #3249).
    if let Some(v) = p.get("paperUnits") {
        page.paper_mm = Some(match v.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("mm" | "millimeters" | "millimetres") => true,
            Some("in" | "inch" | "inches") => false,
            _ => return Err(bad(cmd, "`paperUnits` must be \"mm\" or \"inches\"")),
        });
    }
    if let Some(m) = p.get("margins") {
        let a: Vec<f64> = m.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        match a[..] {
            [l, b, r, t] if a.iter().all(|v| v.is_finite() && (0.0..=1000.0).contains(v)) => page.margins_mm = [l, b, r, t],
            _ => return Err(bad(cmd, "`margins` must be [left, bottom, right, top] in mm")),
        }
    }
    if let Some(v) = p.get("lineweights").and_then(Value::as_bool) {
        page.lineweights = v;
    }
    if let Some(v) = p.get("scaleToFit").and_then(Value::as_bool) {
        page.scale_to_fit = v;
    }
    if let Some(v) = p.get("center").and_then(Value::as_bool) {
        page.center = v;
    }
    if let Some(v) = p.get("plotOffset") {
        let limit = cadcraft_render::paper::MAX_PLOT_OFFSET_MM;
        let a: Vec<f64> = v.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        match a[..] {
            [x, y] if v.as_array().is_some_and(|raw| raw.len() == 2) && a.iter().all(|c| c.is_finite() && c.abs() <= limit) => {
                page.plot_offset = [x, y];
                // A file's own offset groups that the reader took as none (a pair with a bad value)
                // are kept to be written back as they were. An offset set here replaces them: an
                // explicit 0,0 equals what was read, so it would otherwise save the bad values again.
                // They become 0,0, which is what `kept.page` holds for them: a later offset is then
                // written as a change, and one back to 0,0 as the file's own (now 0,0) groups.
                if let Some(kept) = page.file_plot_settings.as_mut()
                    && cadcraft_doc::plot_offset_from_tags(&kept.tags, limit).is_none()
                {
                    for tag in kept.tags.iter_mut().filter(|tag| matches!(tag.code, 46 | 47)) {
                        tag.value = craft_dxf::Value::Real(0.0);
                    }
                }
            }
            _ => return Err(bad(cmd, format!("`plotOffset` must be [x, y], each from -{limit} to {limit}, in millimetres"))),
        }
    }
    if let Some(v) = p.get("scale") {
        page.scale = parse_scale(v).ok_or_else(|| bad(cmd, "`scale` must be positive"))?;
    }
    if let Some(w) = plot_window_param(p, cmd)? {
        page.plot_window = [w.min.x, w.min.y, w.max.x, w.max.y];
    }
    if let Some(v) = str_param(p, "plotArea") {
        let area = cadcraft_render::paper::PlotArea::parse(v)
            .filter(|a| *a != cadcraft_render::paper::PlotArea::Limits)
            .ok_or_else(|| bad(cmd, "`plotArea` must be layout, extents, display or window for a layout"))?;
        // Why: a window with no area would print a blank sheet silently; refuse it instead.
        if area == cadcraft_render::paper::PlotArea::Window && cadcraft_render::paper::page_window(&page).is_err() {
            return Err(bad(cmd, "`plotArea` window needs two finite corners with an area; give `window` [[x1, y1], [x2, y2]]"));
        }
        page.plot_area = area.as_str().into();
    }
    if let Some(v) = str_param(p, "plotStyleTable") {
        page.plot_style_table = v.chars().take(260).collect();
        // A table from the user's plot style folder travels with the drawing.
        plotstyle::keep_folder_copy(s.doc_mut()?, &page.plot_style_table);
    }
    if let Some(v) = p.get("displayPlotStyles").and_then(Value::as_bool) {
        page.show_plot_styles = v;
    }
    if let Some(v) = p.get("plotTransparency").and_then(Value::as_bool) {
        page.plot_transparency = v;
    }
    if changes {
        if let Some(l) = s.doc_mut()?.layouts.iter_mut().find(|l| l.name == name) {
            l.page = page.clone();
        }
        s.touch();
    }
    Ok(json!({ "layout": name, "page": serde_json::to_value(&page).unwrap_or(Value::Null) }))
}

// ---------- plotting ----------

/// Most sheets in one plot (the PDF writer's own limit, `cadcraft_io::pdf::MAX_PAGES`).
const MAX_PLOT_SHEETS: usize = 256;

/// The sheets of a multi-sheet plot, as canonical names: the `layouts` list (`"Model"` or layout
/// names, any case) or `"all"` (Model if it has objects and `include_model_in_all`, then every layout in tab order).
fn plot_sheets(cmd: &str, d: &cadcraft_doc::Drawing, v: &Value, include_model_in_all: bool) -> Result<Vec<String>> {
    let names: Vec<String> = match v {
        Value::String(a) if a.eq_ignore_ascii_case("all") => {
            let mut layouts: Vec<_> = d.layouts.iter().collect();
            layouts.sort_by_key(|l| l.tab_order);
            let model = (include_model_in_all && !d.model.is_empty()).then(|| "Model".to_string());
            model.into_iter().chain(layouts.iter().map(|l| l.name.clone())).collect()
        }
        Value::Array(a) => a
            .iter()
            .map(|n| match n.as_str() {
                Some(n) if n.eq_ignore_ascii_case("model") => Ok("Model".to_string()),
                Some(n) => layout_name(cmd, d, n),
                None => Err(bad(cmd, "`layouts` must be a list of layout names or \"all\"")),
            })
            .collect::<Result<_>>()?,
        _ => return Err(bad(cmd, "`layouts` must be a list of layout names or \"all\"")),
    };
    if names.is_empty() {
        return Err(bad(cmd, "there are no sheets to plot"));
    }
    if names.len() > MAX_PLOT_SHEETS {
        return Err(bad(cmd, format!("at most {MAX_PLOT_SHEETS} sheets fit in one PDF")));
    }
    Ok(names)
}

/// PLOT / EXPORTPDF. Besides the page setup overrides, the plotter takes `layouts?: [name |
/// "Model"] | "all"` (several sheets in one PDF, one page each, labelled with the layout names),
/// `layers?: bool` (drawing layers as PDF layers, default on), `offLayers?: bool` (layers that
/// are off on hidden PDF layers), `links?: [{handle, url}]` (hyperlinks) and `title?`. When
/// `plotArea` is `"layout"`, `layouts: "all"` skips `"Model"` (even when model space is non-empty),
/// while an explicit `"Model"` entry in `layouts` is refused.
fn run_plot(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let hook = io().and_then(|h| h.plot).ok_or_else(|| bad(cmd, "plotting is not available in this build"))?;
    let asked_layout_area =
        str_param(p, "plotArea").and_then(cadcraft_render::paper::PlotArea::parse) == Some(cadcraft_render::paper::PlotArea::Layout);
    // Checked here for a clear error; the plotter resolves the names the same way.
    let sheets = p.get("layouts").map(|v| plot_sheets(cmd, s.doc()?, v, !asked_layout_area)).transpose()?;
    if asked_layout_area && sheets.as_deref().is_some_and(|names| names.iter().any(|n| n.eq_ignore_ascii_case("model"))) {
        return Err(bad(cmd, "a model-space plot has no layout sheet; use extents, display, limits or window"));
    }

    // `layout` and `layouts` must name the same sheet(s), or the reply would name one sheet and the render another.
    if let (Some(n), Some(names)) = (str_param(p, "layout"), sheets.as_deref())
        && !matches!(names, [only] if only.eq_ignore_ascii_case(n))
    {
        return Err(bad(cmd, "`layout` and `layouts` name different sheets; give only one of them"));
    }
    let printer = str_param(p, "printer").map(str::trim).filter(|n| !n.is_empty());
    // One job is printed on one paper: sheets of other sizes would come out clipped.
    if printer.is_some() && sheets.as_ref().is_some_and(|names| names.len() > 1) {
        return Err(bad(cmd, "a printer prints one sheet at a time: plot each layout separately"));
    }
    // A printer always takes the PDF, whatever `output` says.
    let is_image =
        printer.is_none() && p.get("output").and_then(Value::as_str).is_some_and(|o| o.eq_ignore_ascii_case("png") || o.eq_ignore_ascii_case("svg"));
    let space = match str_param(p, "layout") {
        Some(n) if n.eq_ignore_ascii_case("model") => Space::Model,
        Some(n) => Space::Paper(layout_name(cmd, s.doc()?, n)?),
        // A PNG or SVG holds one render: a single `layouts` entry names the sheet to draw (the PDF
        // path resolves `layouts` itself), not whatever space the session happens to show. A
        // `twist` comes with a Model window, so that is read as Model's when Model is plotted.
        None => match sheets.as_deref() {
            Some(names) if sent_twist(p).is_some() && names.iter().any(|n| n.eq_ignore_ascii_case("model")) => Space::Model,
            Some([only]) if is_image => {
                if only.eq_ignore_ascii_case("model") {
                    Space::Model
                } else {
                    Space::Paper(only.clone())
                }
            }
            _ => s.space(),
        },
    };
    let mut opts = if p.is_object() { p.clone() } else { json!({}) };
    if let Some(raw) = p.get("offset") {
        let values = raw
            .as_array()
            .filter(|values| values.len() == 2)
            .ok_or_else(|| bad(cmd, "`offset` must contain exactly two finite millimetre values within ±100000"))?;
        let x = values.first().and_then(Value::as_f64);
        let y = values.get(1).and_then(Value::as_f64);
        if !x.zip(y).is_some_and(|(x, y)| {
            x.is_finite()
                && y.is_finite()
                && x.abs() <= cadcraft_render::paper::MAX_PLOT_OFFSET_MM
                && y.abs() <= cadcraft_render::paper::MAX_PLOT_OFFSET_MM
        }) {
            return Err(bad(cmd, "`offset` must contain exactly two finite millimetre values within ±100000"));
        }
    }
    // A printer takes the PDF (before the output's own checks: an SVG asked for is not what prints).
    if printer.is_some()
        && let Some(o) = opts.as_object_mut()
    {
        o.insert("output".into(), json!("pdf"));
        // Printers feed portrait sheets: a landscape plot comes already turned.
        o.insert("portraitMedia".into(), json!(true));
    }
    if matches!(space, Space::Model)
        && opts.get("output").and_then(Value::as_str).is_some_and(|output| output.eq_ignore_ascii_case("svg"))
        && opts.get("center").and_then(Value::as_bool) == Some(false)
    {
        return Err(bad(cmd, "model-space plot offsets are not supported for SVG; choose PDF/PNG or center the plot"));
    }
    if let Some(o) = opts.as_object_mut() {
        if let Some(v) = p.get("scale") {
            let k = parse_scale(v).ok_or_else(|| bad(cmd, "`scale` must be positive: paper units per drawing unit, or a ratio such as \"1:50\""))?;
            o.insert("scale".into(), json!(k));
        }
        set_plot_area(s, p, cmd, &space, sheets.as_deref(), o)?;
        // Without one, the plotter uses each sheet's page setup.
        match super::plotters::plot_transparency(s, p) {
            Some(t) => o.insert("plotTransparency".into(), json!(t)),
            None => o.remove("plotTransparency"),
        };
    }
    // A PNG or SVG holds one render: several sheets would report `pages: N` but write only one.
    if is_image && sheets.as_ref().is_some_and(|names| names.len() > 1) {
        return Err(bad(cmd, "`layouts` with several sheets needs PDF output; PNG and SVG hold one sheet, so plot each layout separately"));
    }
    super::file::update_room_labels(s)?;
    // The Model tab plots in its live view: on a tiled Model tab the current tile's twist and
    // centre live in the session, while the drawing's saved `*Active` tiles stay at the first
    // tile's view (the untiled record alone follows view changes). Send the override when the
    // live view is turned or the saved tile is (an explicit zero suppresses a stale saved twist);
    // an unrotated plot with no saved twist adds nothing to the plot options.
    let live_model_view = s.state().ok().and_then(|st| st.live_model_view());
    let live_twist = live_model_view.and_then(|v| Drawing::model_plot_twist(v.twist, v.center));
    let saved_twist = s.doc().ok().and_then(Drawing::active_model_view_twist);
    if let Some(v) = live_model_view
        && let Some(o) = opts.as_object_mut()
        && (live_twist.is_some() || saved_twist.is_some())
    {
        o.insert("modelView".into(), json!({ "twist": v.twist, "center": [v.center.x, v.center.y] }));
    }
    let (bytes, notes) = super::file::plot_noted(hook, &s.state()?.shown_drawing(), &space, &opts).map_err(|e| bad(cmd, e))?;
    let layout = match &sheets {
        Some(names) => names.first().cloned().unwrap_or_default(),
        None => space.tab_name().to_string(),
    };
    let pages = sheets.as_ref().map_or(1, Vec::len);
    let format = opts.get("output").and_then(Value::as_str).map(str::to_ascii_lowercase).unwrap_or_else(|| "pdf".into());
    let r = match (printer, str_param(p, "path")) {
        (Some(printer), _) => {
            let copies = p.get("copies").and_then(Value::as_u64).unwrap_or(1);
            let title = format!("{} - {layout}", s.state()?.title);
            let paper = str_param(p, "printerPaper").or_else(|| str_param(p, "paper")).unwrap_or_default();
            let job = super::plotters::print_pdf(cmd, printer, paper, copies, &title, &bytes)?;
            let copies = copies.clamp(1, super::plotters::MAX_COPIES);
            let mut r = json!({ "printer": printer, "job": job, "copies": copies, "bytes": bytes.len(), "layout": layout, "pages": pages });
            super::file::report_notes(s, &mut r, notes);
            r
        }
        (None, Some(_path)) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let path = _path;
                // Exclusively create a fresh temporary file and rename it into place so a planted
                // `<path>.cadcraft-tmp` symlink cannot redirect the plot write (CWE-59).
                crate::file_access::check_write(path).map_err(|e| bad(cmd, e))?;
                let folder = super::file::new_folder(path);
                crate::atomic_write::write_atomic_making_folders(std::path::Path::new(path), &bytes).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
                let mut r = json!({ "path": path, "bytes": bytes.len(), "layout": layout, "pages": pages, "format": format });
                super::file::report_new_folder(s, &mut r, folder);
                super::file::report_notes(s, &mut r, notes);
                r
            }
            #[cfg(target_arch = "wasm32")]
            {
                super::exchange::deliver_file(cmd, _path, &bytes, super::file::deliver())?;
                let mut r = json!({ "path": _path, "bytes": bytes.len(), "layout": layout, "pages": pages, "format": format });
                super::file::report_notes(s, &mut r, notes);
                r
            }
        }
        (None, None) => {
            let mut r = json!({ "data": base64_encode(&bytes), "bytes": bytes.len(), "layout": layout, "pages": pages, "format": format });
            super::file::report_notes(s, &mut r, notes);
            r
        }
    };
    // A table from the user's plot style folder that a plot used travels with the drawing, as
    // one chosen in a page setup does, and Model, which has no page setup dialog of its own,
    // remembers the table it last plotted with. A preview (an image with no file) changes nothing,
    // and so does a plot whose output was refused or failed: this runs only once it is written
    // or the printer has taken it.
    if let Some(table) = str_param(p, "plotStyleTable")
        && (printer.is_some() || str_param(p, "path").is_some() || !is_image)
    {
        // Model is the sheet plotted when `layouts` names it alone, whatever tab is showing.
        let model = match sheets.as_deref() {
            Some(names) => matches!(names, [only] if only.eq_ignore_ascii_case("model")),
            None => matches!(space, Space::Model),
        };
        // Checked first: `doc_mut` copies the drawing, which records an undo step even for no change.
        if plotstyle::table_choice_changes(s.doc()?, table, model) {
            let d = s.doc_mut()?;
            let changed = if model { plotstyle::set_model_table(d, table) } else { plotstyle::keep_folder_copy(d, table) };
            if changed {
                s.touch();
            }
        }
    }
    Ok(r)
}

/// Put the plot's area, window and twist into the plotter options `o` (see [`plot_area_turned`]),
/// for the `sheets` being plotted (`None`: the one current sheet).
fn set_plot_area(s: &Session, p: &Value, cmd: &str, space: &Space, sheets: Option<&[String]>, o: &mut serde_json::Map<String, Value>) -> Result<()> {
    // `twist` belongs to a window plot; no other area takes one.
    o.remove("twist");
    // Several sheets share these options: without a caller's area override each sheet keeps
    // its own page setup, and a live view only applies to the sheet that is showing.
    let per_sheet = sheets.is_some();
    let explicit = p.get("plotArea").is_some() || p.get("window").is_some();
    // Why: PLOT with fit off and no scale asked for the plain 1:1 sheet before a layout could
    // plot an area. An inferred area or window would turn that legacy request into a window
    // plot of the saved setup; explicit area and window options still win.
    let legacy_plain = space.is_paper() && p.get("fit").and_then(Value::as_bool) == Some(false) && p.get("scale").is_none() && !explicit;
    let live_display = match sheets {
        None => true,
        Some([only]) => only.eq_ignore_ascii_case(space.tab_name()),
        Some(_) => false,
    };
    if !legacy_plain && (!per_sheet || explicit || live_display) {
        let (area, window, twist) = plot_area_turned(s, p, cmd, space, live_display, per_sheet)?;
        // Why: rule 15: a layout SVG plot handles the sheet or a window; extents and display
        // are refused instead of reported as a success with the sheet exported.
        if space.is_paper()
            && o.get("output").and_then(Value::as_str).is_some_and(|v| v.eq_ignore_ascii_case("svg"))
            && matches!(area.as_str(), "extents" | "display")
        {
            return Err(bad(cmd, "SVG export for layouts cannot plot extents or display: choose layout or window"));
        }
        o.insert("plotArea".into(), json!(area));
        match window {
            Some(w) => {
                o.insert("window".into(), json!([[w.min.x, w.min.y], [w.max.x, w.max.y]]));
                // Sent at 0 too: the window's own twist replaces the current view's, turned or not.
                if let Some(twist) = twist {
                    o.insert("twist".into(), json!(twist.to_degrees()));
                }
            }
            None => {
                o.remove("window");
            }
        }
    }
    Ok(())
}

/// The two corners of `window: [[x1, y1], [x2, y2]]` or `[x1, y1, x2, y2]` as given (not yet
/// normalized); `None` when the request has no window.
fn plot_window_corners(p: &Value, cmd: &str) -> Result<Option<(Vec2, Vec2)>> {
    // A null `window` is none, as a null `twist` is (the Display area sends one).
    let Some(raw) = p.get("window").filter(|w| !w.is_null()) else { return Ok(None) };
    // Why: an explicit `window` of the wrong type is refused, not read as an omitted one that
    // would fall back to the saved corners.
    let corners = raw.as_array().ok_or_else(|| bad(cmd, "`window` must be [[x1, y1], [x2, y2]]"))?;
    // Why: an explicit window needs exactly two diagonal corners to form one unambiguous
    // bounding box; a flat [x1, y1, x2, y2] is the same rectangle, as the DXF stores it.
    let (a, b) = match corners.as_slice() {
        [a, b] => match (point_value(a), point_value(b)) {
            (Some(a), Some(b)) => (a, b),
            _ => return Err(bad(cmd, "`window` must be [[x1, y1], [x2, y2]]")),
        },
        [x1, y1, x2, y2] => match (x1.as_f64(), y1.as_f64(), x2.as_f64(), y2.as_f64()) {
            (Some(x1), Some(y1), Some(x2), Some(y2)) => (Vec2::new(x1, y1), Vec2::new(x2, y2)),
            _ => return Err(bad(cmd, "`window` must be [x1, y1, x2, y2]")),
        },
        _ => return Err(bad(cmd, "`window` must have exactly two corners: [[x1, y1], [x2, y2]] or [x1, y1, x2, y2]")),
    };
    Ok(Some((a, b)))
}

/// A plot window from `window`, normalized and validated; `None` when the request has no window.
fn plot_window_param(p: &Value, cmd: &str) -> Result<Option<Bounds2>> {
    let Some((a, b)) = plot_window_corners(p, cmd)? else { return Ok(None) };
    cadcraft_render::paper::window_from_corners(a, b).map(Some).map_err(|e| bad(cmd, e))
}

/// The `twist` a caller sends with a Model window; null is none.
fn sent_twist(p: &Value) -> Option<&Value> {
    p.get("twist").filter(|t| !t.is_null())
}

/// [`plot_area`], and for a Model `window` plot sent with a `twist` (degrees), the window as
/// a rectangle square to the view it was picked in, with that twist in radians: the window is
/// square to that view and the plot turns with it, whatever view is current (#3401). Without a
/// `twist` the corners are taken as given, as for any script.
fn plot_area_turned(
    s: &Session,
    p: &Value,
    cmd: &str,
    space: &Space,
    live_display: bool,
    per_sheet: bool,
) -> Result<(String, Option<Bounds2>, Option<f64>)> {
    plot_area_with_twist(s, p, cmd, space, live_display, per_sheet, sent_twist(p))
}

/// The area a plot covers, as the plotter's `plotArea` and an explicit window: the page setup's
/// area when none is asked, the live view for `display` when `live_display`, and the limits for
/// model `limits`. With `per_sheet`, the options go to several sheets: a window or display the
/// caller did not give explicitly is left for each sheet to resolve.
fn plot_area(s: &Session, p: &Value, cmd: &str, space: &Space, live_display: bool, per_sheet: bool) -> Result<(String, Option<Bounds2>)> {
    plot_area_with_twist(s, p, cmd, space, live_display, per_sheet, None).map(|(area, window, _)| (area, window))
}

/// [`plot_area`] with the `twist` a caller may send with a Model `window`. The raw corners must
/// be finite; for a twisted Model window they are in the frame of the view it was picked in, so
/// their non-degeneracy is checked after turning them into that view's coordinates: two world
/// corners with the same X or Y can still form a valid window in a turned view.
fn plot_area_with_twist(
    s: &Session,
    p: &Value,
    cmd: &str,
    space: &Space,
    live_display: bool,
    per_sheet: bool,
    sent_twist: Option<&Value>,
) -> Result<(String, Option<Bounds2>, Option<f64>)> {
    use cadcraft_render::paper::PlotArea;
    let model = matches!(space, Space::Model);
    let asked = match str_param(p, "plotArea") {
        Some(v) => Some(PlotArea::parse(v).ok_or_else(|| bad(cmd, "`plotArea` must be layout, extents, display, window or limits"))?),
        None => None,
    };
    let d = s.doc()?;
    let page = match space {
        Space::Model => cadcraft_render::paper::model_page(d),
        Space::Paper(n) => d.layout(n).map(|l| l.page.clone()).ok_or_else(|| bad(cmd, format!("no layout `{n}`")))?,
    };
    let raw = plot_window_corners(p, cmd)?;
    let asked_area = match asked {
        Some(a) => a,
        // An explicit rectangle is a window plot when the caller names no area.
        None if raw.is_some() => PlotArea::Window,
        None if model => PlotArea::Extents,
        None => PlotArea::for_layout(&page.plot_area),
    };
    let twist = if model && asked_area == PlotArea::Window && raw.is_some() {
        match sent_twist {
            Some(t) => {
                let degrees = t.as_f64().filter(|t| t.is_finite()).ok_or_else(|| bad(cmd, "`twist` must be a number of degrees"))?;
                Some(super::plotters::window_twist(degrees))
            }
            None => None,
        }
    } else {
        None
    };
    let window = match raw {
        None => None,
        Some((a, b)) => match twist {
            Some(twist) => {
                if !a.is_finite() || !b.is_finite() {
                    return Err(bad(cmd, "the plot window needs four finite coordinates"));
                }
                let w = Bounds2::new(a.rotate(twist), b.rotate(twist));
                if !w.min.is_finite() || !w.max.is_finite() || !(w.width().is_finite() && w.height().is_finite()) {
                    return Err(bad(cmd, "the plot window is too large: its width and height must be finite"));
                }
                if !super::plotters::has_area(&w, twist) {
                    return Err(bad(cmd, "the plot area is empty"));
                }
                Some(w)
            }
            None => Some(cadcraft_render::paper::window_from_corners(a, b).map_err(|e| bad(cmd, e))?),
        },
    };
    let area = match asked {
        Some(a) => a,
        // An explicit rectangle is a window plot when the caller names no area.
        None if window.is_some() => PlotArea::Window,
        None if model => PlotArea::Extents,
        None => PlotArea::for_layout(&page.plot_area),
    };
    // Why: a sheet list is resolved per sheet by the renderer, so the tab that happens to be
    // showing must not decide its area (a Model tab has no layout sheet). Limits stays
    // model-only: a list of sheets refuses it rather than lending Model's limits to a sheet.
    if per_sheet && (p.get("plotArea").is_some() || p.get("window").is_some()) {
        match area {
            PlotArea::Limits => return Err(bad(cmd, "`plotArea` limits is only available in Model space")),
            PlotArea::Layout => return Ok(("layout".to_string(), None, None)),
            PlotArea::Extents => return Ok(("extents".to_string(), None, None)),
            PlotArea::Window => return Ok(("window".to_string(), window, twist.filter(|_| window.is_some()))),
            // A single current sheet's display keeps its live view below; other sheets fall back.
            PlotArea::Display if !live_display => return Ok(("display".to_string(), None, None)),
            PlotArea::Display => {}
        }
    }
    let display = (area == PlotArea::Display && live_display).then(|| current_view(s, space)).flatten();
    let frame = cadcraft_render::paper::resolve_plot_frame(d, space, &page, asked, window, display).map_err(|e| bad(cmd, e))?;
    let (area, window) = match frame.area {
        PlotArea::Layout => ("layout".to_string(), None),
        PlotArea::Extents => ("extents".to_string(), None),
        PlotArea::Window => ("window".to_string(), frame.window),
        // A display with no live view is forwarded so the renderer falls back to the extents.
        PlotArea::Display if frame.window.is_none() => ("display".to_string(), None),
        PlotArea::Display => ("display".to_string(), frame.window),
        PlotArea::Limits => ("window".to_string(), frame.window),
    };
    let twist = twist.filter(|_| area == "window" && window.is_some());
    Ok((area, window, twist))
}

/// The current view of `space` as a drawing-space rectangle, using the viewport's aspect;
/// `None` when the space has no live view, so a renderer falls back to the drawn extents.
fn current_view(s: &Session, space: &Space) -> Option<Bounds2> {
    let st = s.state().ok()?;
    let v = st.views.iter().find(|(sp, _)| sp == space).map(|(_, v)| *v)?;
    let (px, py) = s.viewport_px;
    let aspect = if px.is_finite() && py.is_finite() && px > 0.0 && py > 0.0 { px / py } else { 1.0 };
    let half = Vec2::new(v.height * aspect / 2.0, v.height / 2.0);
    Some(Bounds2::new(v.center - half, v.center + half))
}

#[cfg(test)]
mod tests;
