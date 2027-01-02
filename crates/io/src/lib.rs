//! CADCraft file formats: DXF/DWG read, SVG/SVGZ import, LandXML surface import, PDF page conversion and SVG/PNG/JPEG/PDF plotting.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

/// What a DXF file holds that CADCraft doesn't model, kept and written back (#528).
mod dxf_raw;

/// Annotative text, MText and dimensions: AutoCAD's annotation scale contexts.
mod dxf_anno;
/// XCLIP boundaries as SPATIAL_FILTER objects.
mod dxf_clip;
mod dxf_ext;
mod dxf_image;
mod dxf_kept;
mod dxf_layer_states;
mod dxf_mleader;
mod dxf_read;
mod dxf_table;
mod dxf_table_content;
mod dxf_write;
mod dxf_xref;
/// LandXML TIN surfaces as polyface meshes.
mod landxml_read;
pub mod pdf;
pub mod pdf_read;
pub mod plotter;
/// System printers as plot devices, through craft-print.
pub mod printers;
/// Raster image files (PNG, JPEG, BMP, TIFF) decoded to pixels.
pub mod raster;
/// Open → save → reopen comparison and the real-file corpus harness (gaps FF1, FF5).
pub mod roundtrip;
pub mod svg;
mod svg_curves;
mod svg_read;

/// Multilines and their styles (MLINE, MLINESTYLE).
mod dxf_mline;

use cadcraft_doc::read_control::{ReadControl, ReadStage};
use cadcraft_doc::{Drawing, Space};
use cadcraft_geom::Bounds2;
use std::path::{Path, PathBuf};

pub use cadcraft_doc::Format;
pub use craft_dxf::Version;
pub use dxf_raw::{ObjectRecord, object_records};
pub use dxf_read::entity_from_groups;
pub use dxf_write::{DWG_MAX_LINETYPE_ELEMENTS, dwg_compat_lost, dwg_notes, dxf_compat_lost, entity_groups, entity_sub_record, proxies_lost};
pub use pdf::{LayoutArea, PdfOptions, pdf, plot};

/// How a drawing is saved as DXF or DWG.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveOptions {
    /// The file version; `None` saves in the drawing's own version ([`save_version`]).
    pub version: Option<Version>,
    /// Binary instead of ASCII DXF (DXF only; DWG is always binary).
    pub binary: bool,
}

/// The version a drawing is saved in when none is asked for: the version of the file it was
/// read from (`$ACADVER`, the nearest one CADCraft writes), and 2018 for a new drawing.
pub fn save_version(d: &Drawing) -> Version {
    d.header.get("ACADVER").and_then(cadcraft_doc::HVal::as_str).and_then(Version::for_acadver).unwrap_or_default()
}

#[derive(Debug, thiserror::Error)]
pub enum IoError {
    #[error("{0}")]
    Format(String),
    #[error("unsupported file type `{0}`")]
    Unsupported(String),
    /// The read was stopped through its [`ReadControl`] ([`read_controlled`]).
    #[error("the read was cancelled")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, IoError>;

/// Restore CADCraft's public diagnostics after the shared byte bridge supplies generic wording.
fn cadcraft_dwg_message(message: &str) -> String {
    message
        .replace("accepted by this bridge", "CADCraft opens")
        .replace("types this bridge can't preserve", "types CADCraft doesn't keep")
        .replace("this bridge writes", "CADCraft writes")
        .replace("accepted for DWG conversion", "CADCraft converts to DWG")
}

fn dwg_error(message: String) -> IoError {
    IoError::Format(cadcraft_dwg_message(&message))
}

/// How a program runs the DWG reader and writer in a child process (`craft_dwg::worker`).
pub mod dwg_worker {
    pub use craft_dwg::{WORKER_ARG, allow_in_process, serve_if_asked, use_own_worker};
    #[cfg(all(not(target_arch = "wasm32"), not(all(target_os = "freebsd", target_arch = "aarch64"))))]
    pub use craft_dwg::{crash_worker_for_test, use_worker};
}

fn ext(name: impl AsRef<Path>) -> String {
    name.as_ref().extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Read a drawing; the format comes from the content (DXF ASCII/binary, DWG, LandXML) or the
/// name (SVG and gzip-compressed SVGZ).
pub fn read(bytes: &[u8], name: impl AsRef<Path>) -> Result<Drawing> {
    read_source(bytes, name.as_ref()).map(|(d, _)| d)
}

/// [`read`] for a read on another thread (#3830): its stages go to `control`, and once `control`
/// is cancelled it stops at its next check with [`IoError::Cancelled`]. A DXF is checked between
/// sections, every few hundred records and between the passes that put the drawing together; a
/// DWG's conversion can't be stopped once it runs, so it is checked before and after.
pub fn read_controlled(bytes: &[u8], name: impl AsRef<Path>, control: &ReadControl) -> Result<Drawing> {
    read_source_with(bytes, name.as_ref(), control).map(|(d, _)| d)
}

/// [`read`], also returning the DXF rendition a DWG was read through (`None` for other files),
/// which the round-trip harness counts.
pub(crate) fn read_source(bytes: &[u8], name: &Path) -> Result<(Drawing, Option<Vec<u8>>)> {
    read_source_with(bytes, name, &ReadControl::default())
}

#[cfg(test)]
thread_local! {
    /// Tests: cancel the read while its DWG is converted, which can't be stopped from inside.
    pub(crate) static CANCEL_IN_DECODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`read_source`] with a [`ReadControl`] ([`read_controlled`]).
fn read_source_with(bytes: &[u8], name: &Path, control: &ReadControl) -> Result<(Drawing, Option<Vec<u8>>)> {
    let stop = || if control.cancelled() { Err(IoError::Cancelled) } else { Ok(()) };
    stop()?;
    if craft_dwg::is_dwg(bytes) {
        control.stage(ReadStage::ConvertingDwg);
        let decoded = craft_dwg::decode(bytes, craft_dwg::Limits::DEFAULT);
        #[cfg(test)]
        if CANCEL_IN_DECODE.with(std::cell::Cell::get) {
            control.cancel();
        }
        // A cancel that came while the DWG was converted wins over the conversion's own failure.
        stop()?;
        let (dxf, notes) = decoded.map_err(dwg_error)?;
        let mut d = dxf_read::read_with_origin(&dxf, true, control).map_err(|e| match e {
            IoError::Cancelled => IoError::Cancelled,
            e => IoError::Format(format!("{e} (in the DXF converted from this DWG)")),
        })?;
        // As for the other formats below: a cancel after the reader's last check is still a cancel.
        stop()?;
        d.read_notes = notes.into_iter().map(|note| cadcraft_dwg_message(&note)).collect();
        return Ok((d, Some(dxf)));
    }
    let d = match (Format::from_path(name), ext(name).as_str()) {
        (Some(Format::Svg | Format::Svgz), _) => svg_read::read(bytes),
        // A DXF named `.xml` is still read by its content.
        (Some(Format::LandXml), _) if !cadcraft_doc::is_xml(bytes) => dxf_read::read_with_origin(bytes, false, control).map_err(|err| match err {
            IoError::Cancelled => IoError::Cancelled,
            _ => IoError::Format("this XML file is not LandXML".into()),
        }),
        (Some(Format::LandXml), _) => landxml_read::read(bytes, control),
        // Before DXF, which a name without an extension also means.
        (_, _) if landxml_read::is_landxml(bytes) => landxml_read::read(bytes, control),
        (Some(Format::Dxf), _) => dxf_read::read_with_origin(bytes, false, control),
        (_, e) if bytes.len() > 4 => dxf_read::read_with_origin(bytes, false, control).map_err(|err| match err {
            IoError::Cancelled => IoError::Cancelled,
            _ => IoError::Unsupported(e.to_string()),
        }),
        (_, e) => Err(IoError::Unsupported(e.to_string())),
    }?;
    stop()?;
    Ok((d, None))
}

/// Write a drawing in the format chosen by the name's extension. Images (PNG, JPEG, SVG, PDF) show
/// model space fitted to its extents. DXF and DWG are written in the drawing's version
/// ([`save_version`]), DXF as ASCII.
pub fn write(d: &Drawing, name: impl AsRef<Path>) -> Result<Vec<u8>> {
    write_framed(d, name, None)
}

/// The drawing as a DXF to recover it from after a crash, in its own version: as [`write`] makes it,
/// but with what a save of that version leaves out where the file can hold it all the same (#4870).
pub fn write_recovery(d: &Drawing) -> Result<Vec<u8>> {
    let version = save_version(d);
    match dxf_write::recovery_tags(d, version) {
        Some(tags) if version.utf8() => Ok(craft_dxf::write_ascii_as(&tags, true).into_bytes()),
        Some(tags) => Ok(craft_dxf::write_ascii_in(&tags, &dxf_write::code_page(d, version))),
        None => write(d, "recovery.dxf"),
    }
}

/// Like [`write`], with the DXF/DWG version and binary DXF chosen by `opts`. Binary applies to
/// DXF only; asking for it with another format is an error.
pub fn write_with(d: &Drawing, name: impl AsRef<Path>, opts: &SaveOptions) -> Result<Vec<u8>> {
    let name = name.as_ref();
    let version = opts.version.unwrap_or_else(|| save_version(d));
    match Format::from_path(name) {
        Some(Format::Dxf) => {
            let tags = dxf_write::tags(d, version);
            // Before 2007 the text is in the code page the header declares.
            let code_page = dxf_write::code_page(d, version);
            Ok(match (opts.binary, version.utf8()) {
                (true, true) => craft_dxf::write_binary(&tags, true).map_err(|e| IoError::Format(e.to_string()))?,
                (true, false) => craft_dxf::write_binary_in(&tags, &code_page).map_err(|e| IoError::Format(e.to_string()))?,
                (false, true) => craft_dxf::write_ascii_as(&tags, true).into_bytes(),
                (false, false) => craft_dxf::write_ascii_in(&tags, &code_page),
            })
        }
        // The DWG bridge reads our R2000 DXF and writes the DWG at the version asked for. Without
        // one, at least 2004: R2000 DWG has no true colours, transparency, table styles or
        // gradients, so a drawing from an R2000 DXF doesn't lose them by default.
        Some(Format::Dwg | Format::Dwt) if !opts.binary => {
            write_dwg(d, opts.version.unwrap_or_else(|| version.max(Version::R2004))).map(|(dwg, _)| dwg)
        }
        _ if opts.binary => Err(IoError::Format(format!("binary output is for DXF files, not `{}`", ext(name)))),
        _ => write_framed(d, name, None),
    }
}

/// [`write_with`], also returning what the file leaves out of the drawing: for a DWG, how many
/// records of each DXF type the DWG writer can't write (other programs' custom entities and
/// objects); for other formats, nothing.
pub fn write_noted(d: &Drawing, name: impl AsRef<Path>, opts: &SaveOptions) -> Result<(Vec<u8>, craft_dwg::Unwritten)> {
    let name = name.as_ref();
    if matches!(Format::from_path(name), Some(Format::Dwg | Format::Dwt)) && !opts.binary {
        return write_dwg(d, opts.version.unwrap_or_else(|| save_version(d).max(Version::R2004)));
    }
    write_with(d, name, opts).map(|b| (b, craft_dwg::Unwritten::new()))
}

/// The DWG bridge reads our R2000 DXF and writes the DWG at `version`, in the DWG worker when
/// there is one. The objects CADCraft keeps without modelling them are still in the groups of the
/// file they came from (`Foreign::version`, not `$ACADVER`, which SAVEAS changes), and the bridge
/// reads them as that version.
fn write_dwg(d: &Drawing, version: Version) -> Result<(Vec<u8>, craft_dwg::Unwritten)> {
    let (bridge, omitted) = dxf_write::dwg_bridge(d, version)?;
    let (bytes, mut unwritten) = craft_dwg::encode_kept_noted(bridge.as_bytes(), version.code(), d.foreign.version.as_deref()).map_err(dwg_error)?;
    for (kind, omitted) in omitted {
        let count = unwritten.entry(kind).or_default();
        *count = count.saturating_add(omitted);
    }
    Ok((bytes, unwritten))
}

/// Like [`write`], but image formats (PNG, JPEG, SVG, PDF) show `window` (a model-space rectangle in
/// drawing units, centred and scaled to fit the image without distortion) instead of the
/// extents. Formats that are not images (DXF, DWG) ignore the window. The window is checked with
/// [`check_window`].
pub fn write_framed(d: &Drawing, name: impl AsRef<Path>, window: Option<Bounds2>) -> Result<Vec<u8>> {
    write_framed_noted(d, name, window).map(|(bytes, _)| bytes)
}

/// [`write_framed`], also returning notes: what an image (PNG, JPEG, SVG, PDF) draws short of
/// the drawing because of a render limit (dashed runs drawn continuous, objects left out;
/// [`PlotLoss::notes`]) and an SVG with no geometry despite a populated model.
/// DXF and DWG have no image notes.
pub fn write_framed_noted(d: &Drawing, name: impl AsRef<Path>, window: Option<Bounds2>) -> Result<(Vec<u8>, Vec<String>)> {
    write_framed_noted_with_background(d, name, window, svg::SvgBackground::White)
}

/// Like [`write_framed_noted`], with the page background of an SVG output (`white` by default;
/// `transparent` omits the full-page white rectangle). Other formats ignore it.
pub fn write_framed_noted_with_background(
    d: &Drawing,
    name: impl AsRef<Path>,
    window: Option<Bounds2>,
    background: svg::SvgBackground,
) -> Result<(Vec<u8>, Vec<String>)> {
    write_framed_noted_with_svg(d, name, window, svg::SvgOptions { background, true_size: None })
}

/// Like [`write_framed_noted`], with the options of an SVG output. Other formats ignore them.
pub fn write_framed_noted_with_svg(
    d: &Drawing,
    name: impl AsRef<Path>,
    window: Option<Bounds2>,
    options: svg::SvgOptions,
) -> Result<(Vec<u8>, Vec<String>)> {
    write_framed_noted_with_layers(d, name, window, svg::SvgLayerOptions { svg: options, layer_groups: false })
}

/// Like [`write_framed_noted_with_svg`], with the objects of each layer in a group of their own
/// when `options` ask for it (only at a true size). Other formats ignore the options.
pub fn write_framed_noted_with_layers(
    d: &Drawing,
    name: impl AsRef<Path>,
    window: Option<Bounds2>,
    options: svg::SvgLayerOptions,
) -> Result<(Vec<u8>, Vec<String>)> {
    let name = name.as_ref();
    // A drawing template (.dwt) is DWG content.
    let format = Format::from_path(name);
    if format == Some(Format::Dwt) {
        let mut dwg = name.as_os_str().to_owned();
        dwg.push(".dwg");
        return write_framed_noted_with_layers(d, PathBuf::from(dwg), None, options);
    }
    if let Some(w) = &window
        && is_image(name)
    {
        check_window(w)?;
    }
    let mut notes = Vec::new();
    let (bytes, loss) = match format {
        Some(Format::Dxf | Format::Dwg) => (write_with(d, name, &SaveOptions::default())?, PlotLoss::default()),
        Some(Format::Svg) => {
            let output = match options.svg.true_size {
                Some(mm) => svg::render_true_size(d, &Space::Model, window, options, mm)?,
                None => svg::render(d, &Space::Model, window, true, options.svg.background),
            };
            if !d.model.is_empty() && !output.has_geometry {
                notes.push("SVG contains no drawing geometry. Check for hidden or unsupported entities in model space.".to_owned());
            }
            if output.covers_moved {
                notes.push(
                    "The objects are grouped by layer, so a fill, an image or a wipeout may hide other objects than in the drawing.".to_owned(),
                );
            }
            (output.svg.into_bytes(), output.loss)
        }
        Some(Format::Png) => png_framed_noted(d, &Space::Model, 2400, 1600, window)?,
        Some(Format::Jpg) => framed_noted(d, &Space::Model, (2400, 1600), window, cadcraft_render::raster::render_jpeg)?,
        // An export is not a plot of the Model tab: it stays in plan, as the SVG and PNG
        // exports do, whatever twist the saved `*Active` tile holds.
        Some(Format::Pdf) => {
            let o = PdfOptions { compress: true, window, model_view: Some((0.0, cadcraft_geom::Vec2::ZERO)), ..PdfOptions::default() };
            pdf::pdf_noted(d, &Space::Model, &o)?
        }
        _ => return Err(IoError::Unsupported(ext(name))),
    };
    notes.extend(loss.notes());
    Ok((bytes, notes))
}

/// [`write_framed_noted_with_background`], without the notes.
pub fn write_framed_with_background(d: &Drawing, name: impl AsRef<Path>, window: Option<Bounds2>, background: svg::SvgBackground) -> Result<Vec<u8>> {
    write_framed_noted_with_background(d, name, window, background).map(|(bytes, _)| bytes)
}

/// The note for `n` dashed runs an output drew continuous because of a dash limit
/// ([`cadcraft_render::DisplayList::undashed`]), or `None` when there are none.
pub fn undashed_note(n: usize) -> Option<String> {
    let runs = if n == 1 { "run" } else { "runs" };
    (n > 0).then(|| {
        format!(
            "{n} dashed {runs} (each a line, a curve or a polyline segment) drawn continuous: past the dash limit of {} pattern elements per run or {} per drawing",
            cadcraft_render::MAX_RUN_DASH_ELEMENTS,
            cadcraft_render::MAX_DASH_ELEMENTS
        )
    })
}

/// What a plot or an image export left short of the drawing because of a render limit, taken from
/// its display lists ([`cadcraft_render::DisplayList`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlotLoss {
    /// Dashed runs drawn continuous ([`cadcraft_render::DisplayList::undashed`]).
    pub undashed: usize,
    /// Objects, block contents or plot style details missing ([`cadcraft_render::DisplayList::left_out`]).
    pub left_out: bool,
}

impl PlotLoss {
    /// What `list` left out.
    pub fn of(list: &cadcraft_render::DisplayList) -> PlotLoss {
        PlotLoss { undashed: list.undashed, left_out: list.left_out }
    }

    /// The loss of two parts of one output (the pages of a PDF).
    pub fn plus(self, other: PlotLoss) -> PlotLoss {
        PlotLoss { undashed: self.undashed.saturating_add(other.undashed), left_out: self.left_out || other.left_out }
    }

    /// One note for each kind of loss, empty when nothing was left short.
    pub fn notes(self) -> Vec<String> {
        undashed_note(self.undashed).into_iter().chain(left_out_note(self.left_out)).collect()
    }
}

/// The note for an output that is missing objects because the drawing is past a render limit
/// ([`cadcraft_render::DisplayList::left_out`]), or `None` when `left_out` is false.
pub fn left_out_note(left_out: bool) -> Option<String> {
    left_out.then(|| limits_text(cadcraft_render::MAX_DISPLAY_POINTS, cadcraft_render::MAX_DISPLAY_PRIMS, cadcraft_render::MAX_BLOCK_EXPANSION))
}

/// The note's text for these limits. The primitive limit is named only where it is below the
/// point limit (32-bit targets, the web build), the one a drawing of many small primitives hits
/// first there.
fn limits_text(points: usize, prims: usize, blocks: usize) -> String {
    let prims = if prims < points { format!(", {prims} primitives") } else { String::new() };
    let viewports = cadcraft_render::MAX_VIEWPORTS;
    format!(
        "the drawing is past a render limit ({points} points{prims}, {blocks} block contents, {viewports} viewports on a layout or the fill and clip caps): objects drawn after the limit was reached, or plot style details, were left out (the limit counts everything built for the output, also what lies outside a window of it)"
    )
}

/// Whether `name` is written as an image (PNG, JPEG, SVG, PDF), i.e. whether framing applies to it.
pub fn is_image(name: impl AsRef<Path>) -> bool {
    Format::from_path(name).is_some_and(Format::is_image)
}

/// Largest coordinate magnitude accepted in an export window.
pub const MAX_WINDOW_COORD: f64 = 1.0e12;

/// Validate an export window: finite corners within ±[`MAX_WINDOW_COORD`], and a width and height
/// that are positive and not vanishingly small next to the coordinates (at least 1e-9 of the
/// largest coordinate magnitude, and at least 1e-9 drawing units).
pub fn check_window(w: &Bounds2) -> Result<()> {
    let coords = [w.min.x, w.min.y, w.max.x, w.max.y];
    if coords.iter().any(|c| !c.is_finite()) {
        return Err(IoError::Format("export window: coordinates must be finite numbers".into()));
    }
    let mag = coords.iter().fold(0.0_f64, |m, c| m.max(c.abs()));
    if mag > MAX_WINDOW_COORD {
        return Err(IoError::Format(format!("export window: coordinates must lie within ±{MAX_WINDOW_COORD:e}")));
    }
    let min_side = mag.max(1.0) * 1e-9;
    let (width, height) = (w.max.x - w.min.x, w.max.y - w.min.y);
    if !(width >= min_side && height >= min_side) {
        return Err(IoError::Format(format!("export window: width and height must be positive (got {width} x {height})")));
    }
    Ok(())
}

/// Render a space to PNG, fitted to its extents.
pub fn png(d: &Drawing, space: &Space, width: u32, height: u32) -> Result<Vec<u8>> {
    png_framed(d, space, width, height, None)
}

/// Render a space to PNG showing `window` (centred, fitted without margin), or fitted to its
/// extents (5% margin) when `window` is `None`. Objects are drawn with their transparency, as on
/// screen.
pub fn png_framed(d: &Drawing, space: &Space, width: u32, height: u32, window: Option<Bounds2>) -> Result<Vec<u8>> {
    png_framed_noted(d, space, width, height, window).map(|(png, _)| png)
}

/// [`png_framed`], also returning what it left short of the drawing because of a render limit.
pub fn png_framed_noted(d: &Drawing, space: &Space, width: u32, height: u32, window: Option<Bounds2>) -> Result<(Vec<u8>, PlotLoss)> {
    framed_noted(d, space, (width, height), window, cadcraft_render::raster::render_png)
}

type Encode = fn(&cadcraft_render::DisplayList, &cadcraft_render::raster::View, &cadcraft_render::raster::RasterOptions) -> Option<Vec<u8>>;

/// [`png_framed_noted`] in the raster format `encode` writes.
fn framed_noted(d: &Drawing, space: &Space, (width, height): (u32, u32), window: Option<Bounds2>, encode: Encode) -> Result<(Vec<u8>, PlotLoss)> {
    let list = cadcraft_render::build(d, space, &cadcraft_render::Options { transparency: true, ..cadcraft_render::Options::default() });
    let view = png_view(&list.bounds, width, height, window);
    let image = encode(&list, &view, &cadcraft_render::raster::RasterOptions::default()).ok_or_else(|| IoError::Format("render failed".into()))?;
    Ok((image, PlotLoss::of(&list)))
}

/// The raster view a PNG export uses.
pub fn png_view(extents: &Bounds2, width: u32, height: u32, window: Option<Bounds2>) -> cadcraft_render::raster::View {
    match window {
        Some(w) => cadcraft_render::raster::View::fit(&w, width, height, 0.0),
        None => cadcraft_render::raster::View::fit(extents, width, height, 0.05),
    }
}

pub fn read_dxf(bytes: &[u8]) -> Result<Drawing> {
    dxf_read::read(bytes)
}
/// The drawing as R2000 ASCII DXF, whatever its own version ([`write_with`] chooses one).
pub fn write_dxf(d: &Drawing) -> String {
    dxf_write::write(d)
}

/// Regions, written as closed polylines.
mod dxf_region;

#[cfg(test)]
mod tests;
