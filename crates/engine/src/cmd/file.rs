//! File menu: new, close, switching drawings. Open/save of DWG/DXF go through the io layer,
//! registered by the host (desktop/CLI) via [`crate::cmd::file::set_io`]. On the web, where there is
//! no file system, saved files reach the user through the host's [`crate::cmd::file::set_deliver`].

mod pgp;
mod template;

use std::sync::OnceLock;

use cadcraft_doc::read_control::{ReadControl, ReadStage};
use cadcraft_doc::{Drawing, Format};
pub use craft_dxf::Version;
use serde_json::{Value, json};

use super::{CommandSpec, EngineError, Interactive, always, bad, bool_or, find_command, ok, str_param};

use crate::{Accept, Input, Prompt, Result, Session, Step};

/// The rules the Command Aliases dialog checks before it sends an alias to ALIASEDIT.
pub use pgp::{
    MAX_ALIAS_PROFILE_BYTES, MAX_ALIASES, alias_name, alias_profile, built_in_alias_off, command_id, restore_aliases, user_alias_command,
    user_aliases_starting_with,
};
pub(crate) use pgp::{greek_alias, specs as alias_specs, user_alias};
pub use template::clean_template;

/// Largest drawing accepted from a local path, matching the per-file xref limit. A path naming an
/// endless device must be rejected before it exhausts memory (CWE-400), so native opens read
/// through [`crate::capped_read`] rather than buffering to EOF.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_DRAWING_BYTES: usize = 512 << 20;
/// Largest `.scr` script accepted from a local path.
#[cfg(not(target_arch = "wasm32"))]
const MAX_SCRIPT_BYTES: usize = 64 << 20;

/// Plot a space to PDF bytes with JSON options (`{paper?, landscape?, fit?, lineweights?, …}`).
pub type PlotHook = fn(&Drawing, &cadcraft_doc::Space, &Value) -> std::result::Result<Vec<u8>, String>;

/// File format hooks (installed by the app so the engine stays I/O-agnostic and wasm-safe).
pub struct IoHooks {
    pub read: fn(&[u8], &str) -> std::result::Result<Drawing, String>,
    pub write: fn(&Drawing, &str) -> std::result::Result<Vec<u8>, String>,
    /// PLOT / EXPORTPDF (optional: builds without a plotter report "not available").
    pub plot: Option<PlotHook>,
}

static IO: OnceLock<IoHooks> = OnceLock::new();

pub fn set_io(h: IoHooks) {
    let _ = IO.set(h);
}
pub fn io() -> Option<&'static IoHooks> {
    IO.get()
}

/// Optional host adjustment to the drawing being saved, after its view has been set.
/// The hook receives a private copy. It must not panic: on builds that unwind we
/// can discard its changes and save normally, but an abort cannot be caught.
pub type SaveCopyHook = fn(&mut Drawing);

static SAVE_COPY_HOOK: OnceLock<SaveCopyHook> = OnceLock::new();

/// Install a [`SaveCopyHook`] for [`drawing_to_save`] (SAVE, QSAVE and SAVEAS).
/// The first registration wins, as for [`set_io`]. Autosave and image exports
/// do not call it.
pub fn set_save_copy_hook(f: SaveCopyHook) {
    let _ = SAVE_COPY_HOOK.set(f);
}

/// [`IoHooks::read`] that also takes the [`ReadControl`] of a read on another thread: the reader
/// reports its stages to it and stops, with an error, once it is cancelled (#3830).
pub type ControlledRead = fn(&[u8], &str, &ReadControl) -> std::result::Result<Drawing, String>;

static CONTROLLED_READ: OnceLock<ControlledRead> = OnceLock::new();

/// Install the [`ControlledRead`] (optional: without it [`read_file_with`] uses
/// [`IoHooks::read`], which can only be stopped before and after it runs). Only
/// [`read_file_with`] uses it; [`read_file`] and every other read keep [`IoHooks::read`].
pub fn set_controlled_read(f: ControlledRead) {
    let _ = CONTROLLED_READ.set(f);
}

/// The end of the message of a read stopped by its [`ReadControl`] ([`read_file_with`]).
pub const OPEN_CANCELLED: &str = "the open was cancelled";

/// The page background of an SVG export (`EXPORT`'s `background` option).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageBackground {
    #[default]
    White,
    Transparent,
}

impl ImageBackground {
    /// Parse `white` or `transparent` (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("white") {
            Some(Self::White)
        } else if s.eq_ignore_ascii_case("transparent") {
            Some(Self::Transparent)
        } else {
            None
        }
    }
}

/// How an SVG export is written (`EXPORT`'s `background` and `trueSize` options).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageOptions {
    pub background: ImageBackground,
    /// Millimetres per drawing unit for a picture at its true size; `None` for one to look at.
    pub true_size: Option<f64>,
}

/// [`ImageOptions`] and `EXPORT`'s `layerGroups` option, for the writer of [`set_layered_io`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayeredImageOptions {
    pub image: ImageOptions,
    /// One named group per layer; only with `image.true_size`.
    pub layer_groups: bool,
}

/// [`IoHooks::write`] and [`IoHooks::plot`] that also return what an image (PNG, JPEG, SVG, PDF) draws
/// short of the drawing because of a render limit, one note each, such as dashed lines drawn
/// continuous past the dash limit (installed by the app with the image writers, a lower layer;
/// see `cadcraft_io::write_framed_noted` and `cadcraft_io::plotter::plot_noted`). EXPORT, QSAVE
/// and SAVEAS to an image, `document.bytes` and PLOT (so PUBLISH and PDFBOOK, sheet by sheet)
/// report them; without the hooks they write through [`IoHooks`] with no such notes. The app
/// installs the same writers as its [`IoHooks`].
pub struct NotedIo {
    pub write: fn(&Drawing, &str, ImageOptions) -> std::result::Result<(Vec<u8>, Vec<String>), String>,
    pub plot: fn(&Drawing, &cadcraft_doc::Space, &Value) -> std::result::Result<(Vec<u8>, Vec<String>), String>,
}

static NOTED_IO: OnceLock<NotedIo> = OnceLock::new();

/// [`NotedIo::write`] that also takes [`LayeredImageOptions`]; the same writer as that of
/// [`NotedIo`] with the choice of a group for each layer (installed by the app with the image
/// writers). An export that asks for the groups needs it.
pub type LayeredWrite = fn(&Drawing, &str, LayeredImageOptions) -> std::result::Result<(Vec<u8>, Vec<String>), String>;

static LAYERED_IO: OnceLock<LayeredWrite> = OnceLock::new();

pub fn set_layered_io(write: LayeredWrite) {
    let _ = LAYERED_IO.set(write);
}

pub fn set_noted_io(h: NotedIo) {
    let _ = NOTED_IO.set(h);
}

/// Drawing files refer to shape files even when no entity uses a loaded linetype. CADCraft
/// embeds this shape in its executable, not in the drawing; other CAD programs need the file.
/// Do not create or overwrite a separate file implicitly during save.
fn drawing_support_note(d: &Drawing, name: &str) -> Option<String> {
    let file = cadcraft_doc::library::SOFT_INSULATION_SHAPE_FILE;
    let referenced = is_drawing_file(name)
        && d.linetypes.iter().any(|lt| {
            lt.pattern.iter().any(|el| {
                el.shape.is_some()
                    && el.style.as_deref().is_some_and(|style| {
                        style.eq_ignore_ascii_case(file) || d.text_style(style).is_some_and(|ts| ts.font.eq_ignore_ascii_case(file))
                    })
            })
        });
    referenced.then(|| format!("This drawing references {file}. Drawing files do not embed it. When sharing with another CAD program, provide the exact SHX file from CADCraft's source tree (crates/fonts/src/shx/)."))
}

/// `d` written as `name` with the image's notes ([`NotedIo::write`]) and the `options` of an
/// SVG, or through `hooks.write` with none when the app installed no [`NotedIo`].
pub(crate) fn write_noted(hooks: &IoHooks, d: &Drawing, name: &str, options: ImageOptions) -> std::result::Result<(Vec<u8>, Vec<String>), String> {
    write_noted_layered(hooks, d, name, LayeredImageOptions { image: options, layer_groups: false })
}

/// [`write_noted`] with `options`' choice of a group for each layer ([`LayeredWrite`]); one that asks for
/// the groups is refused when the app installed no such writer.
pub(crate) fn write_noted_layered(
    hooks: &IoHooks,
    d: &Drawing,
    name: &str,
    options: LayeredImageOptions,
) -> std::result::Result<(Vec<u8>, Vec<String>), String> {
    let (bytes, mut notes) = match (options.layer_groups, LAYERED_IO.get(), NOTED_IO.get()) {
        (true, Some(write), _) => write(d, name, options),
        (true, None, _) => Err("the SVG options are not available in this build".into()),
        (false, _, Some(n)) => (n.write)(d, name, options.image),
        (false, _, None) if options.image == ImageOptions::default() => (hooks.write)(d, name).map(|bytes| (bytes, Vec::new())),
        (false, _, None) => Err("the SVG options are not available in this build".into()),
    }?;
    notes.extend(drawing_support_note(d, name));
    Ok((bytes, notes))
}

/// `d` plotted with the plot's notes ([`NotedIo::plot`]), or through `hook` with none when the
/// app installed no [`NotedIo`].
pub(crate) fn plot_noted(
    hook: PlotHook,
    d: &Drawing,
    space: &cadcraft_doc::Space,
    opts: &Value,
) -> std::result::Result<(Vec<u8>, Vec<String>), String> {
    match NOTED_IO.get() {
        Some(n) => (n.plot)(d, space, opts),
        None => hook(d, space, opts).map(|bytes| (bytes, Vec::new())),
    }
}

/// An entity as DXF groups and back, for AutoLISP's `entget`, `entmake` and `entmod`
/// (installed by the app with the DXF reader and writer, a lower layer).
pub struct EntityCodec {
    /// The entity's type name and the groups of its record, without its `0` group.
    pub groups: fn(&Drawing, &cadcraft_doc::Entity) -> (String, Vec<craft_dxf::Tag>),
    /// An entity from a type name and groups.
    pub entity: fn(&str, &[craft_dxf::Tag]) -> Option<(cadcraft_doc::Common, cadcraft_doc::EntityKind)>,
}

static CODEC: OnceLock<EntityCodec> = OnceLock::new();

pub fn set_entity_codec(c: EntityCodec) {
    let _ = CODEC.set(c);
}
pub fn entity_codec() -> Option<&'static EntityCodec> {
    CODEC.get()
}

/// One record written after an entity's own, at `index` (an INSERT's ATTRIB, then its SEQEND):
/// its type name and the groups of its record, without its `0` group. AutoLISP's `entnext` and
/// `entget` reach an INSERT's attributes through it, one record at a time (the attributes have no
/// handle of their own in the drawing). Installed by the app with the DXF writer, a lower layer;
/// optional, so a host without one simply has no such records ([`EntityCodec`] is unchanged).
pub type EntitySubRecord = fn(&Drawing, &cadcraft_doc::Entity, usize) -> Option<(String, Vec<craft_dxf::Tag>)>;

static SUB_RECORD: OnceLock<EntitySubRecord> = OnceLock::new();

// This thread hid the optional provider ([`without_entity_sub_record`], tests only).
#[cfg(test)]
thread_local! {
    static SUB_RECORD_HIDDEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_entity_sub_record(f: EntitySubRecord) {
    let _ = SUB_RECORD.set(f);
}
pub fn entity_sub_record() -> Option<EntitySubRecord> {
    #[cfg(test)]
    if SUB_RECORD_HIDDEN.with(std::cell::Cell::get) {
        return None;
    }
    SUB_RECORD.get().copied()
}

/// Run `f` as a host that did not install [`EntitySubRecord`]: `entnext` must walk the drawing's
/// entities as it did before the provider existed. Tests only.
#[cfg(test)]
pub(crate) fn without_entity_sub_record<R>(f: impl FnOnce() -> R) -> R {
    struct Unhide;
    impl Drop for Unhide {
        fn drop(&mut self) {
            SUB_RECORD_HIDDEN.with(|h| h.set(false));
        }
    }
    SUB_RECORD_HIDDEN.with(|h| h.set(true));
    let _unhide = Unhide;
    f()
}

/// The drawing's non-graphic records as written (tables, BLOCK records, objects): each one's
/// type, groups after the type and role (see [`cadcraft_doc::foreign::ForeignKey`]). AutoLISP's
/// `namedobjdict`, `tblobjname` and `handent` of non-graphic objects read them (installed by the
/// app with the DXF writer, a lower layer; kept apart from [`EntityCodec`] so hosts that only
/// need entities don't have to provide it).
pub type ObjectRecords = fn(&Drawing) -> Vec<(String, Vec<craft_dxf::Tag>, Option<cadcraft_doc::foreign::ForeignKey>)>;

static OBJECT_RECORDS: OnceLock<ObjectRecords> = OnceLock::new();

pub fn set_object_records(f: ObjectRecords) {
    let _ = OBJECT_RECORDS.set(f);
}
pub fn object_records() -> Option<ObjectRecords> {
    OBJECT_RECORDS.get().copied()
}

/// What a DXF of a version before 2007 leaves out of a drawing because it has no form for a
/// proxy's separate string stream, counted by DXF type (installed by the app with the DXF writer,
/// a lower layer, which finds it by writing; see `cadcraft_io::proxies_lost`). Without it the
/// proxies themselves are counted ([`cadcraft_doc::foreign::proxies_dropped_before_2007`]).
pub type ProxiesLost = fn(&Drawing, Version) -> std::collections::BTreeMap<String, usize>;

static PROXIES_LOST: OnceLock<ProxiesLost> = OnceLock::new();

pub fn set_proxies_lost(f: ProxiesLost) {
    let _ = PROXIES_LOST.set(f);
}

/// Version-specific DWG compatibility omissions, counted by the host's actual writer.
pub type DwgCompatLost = fn(&Drawing, Version) -> std::collections::BTreeMap<String, usize>;

static DWG_COMPAT_LOST: OnceLock<DwgCompatLost> = OnceLock::new();

pub fn set_dwg_compat_lost(f: DwgCompatLost) {
    let _ = DWG_COMPAT_LOST.set(f);
}

/// Version-specific DXF omissions of kept objects, counted by the host's actual writer (see
/// `cadcraft_io::dxf_compat_lost`).
pub type DxfCompatLost = fn(&Drawing, Version) -> std::collections::BTreeMap<String, usize>;

static DXF_COMPAT_LOST: OnceLock<DxfCompatLost> = OnceLock::new();

pub fn set_dxf_compat_lost(f: DxfCompatLost) {
    let _ = DXF_COMPAT_LOST.set(f);
}

/// Writes a drawing as a DXF to recover it from after a crash (see `cadcraft_io::write_recovery`).
pub type RecoveryWrite = fn(&Drawing) -> std::result::Result<Vec<u8>, String>;

static RECOVERY_WRITE: OnceLock<RecoveryWrite> = OnceLock::new();

pub fn set_recovery_write(f: RecoveryWrite) {
    let _ = RECOVERY_WRITE.set(f);
}

/// The drawing as autosave writes it: by [`set_recovery_write`]'s writer, else as a DXF save.
/// `None` when the build has no file formats.
pub(crate) fn recovery_writer() -> Option<RecoveryWrite> {
    let as_saved: RecoveryWrite =
        |d| io().map_or_else(|| Err("file formats are not available in this build".into()), |h| (h.write)(d, "autosave.dxf"));
    RECOVERY_WRITE.get().copied().or_else(|| io().map(|_| as_saved))
}

/// Notes on what a DWG keeps of a drawing only in part, such as a linetype with more dash
/// elements than a DWG can count (installed by the app with the DWG writer, a lower layer; see
/// `cadcraft_io::dwg_notes`).
pub type DwgNotes = fn(&Drawing, Version) -> Vec<String>;

static DWG_NOTES: OnceLock<DwgNotes> = OnceLock::new();

pub fn set_dwg_notes(f: DwgNotes) {
    let _ = DWG_NOTES.set(f);
}

/// The [`DwgNotes`] of `d`, the drawing a DWG save writes at `version`: none without the hook.
pub fn dwg_notes(d: &Drawing, version: Version) -> Vec<String> {
    DWG_NOTES.get().map(|f| f(d, version)).unwrap_or_default()
}

/// Say on the command line what the DWG just written keeps only in part (`notes`, from
/// [`dwg_notes`]), and list it in the result's `warnings`.
pub(crate) fn report_dwg_notes(s: &mut Session, r: &mut Value, notes: Vec<String>) {
    report_notes(s, r, notes);
}

/// Say each of `notes` on the command line and add them to the result's `warnings`.
pub(crate) fn report_notes(s: &mut Session, r: &mut Value, notes: Vec<String>) {
    if notes.is_empty() {
        return;
    }
    for note in &notes {
        s.echo(note.clone());
    }
    if let Some(o) = r.as_object_mut() {
        match o.get_mut("warnings").and_then(Value::as_array_mut) {
            Some(list) => list.extend(notes.into_iter().map(Value::String)),
            None => {
                o.insert("warnings".into(), json!(notes));
            }
        }
    }
}

/// What a DXF of `version` leaves out of `d` for its proxies' string streams (#3229): empty from
/// 2007 on. `d` is written as committed (a reference edit's working copies are not in the file).
fn proxies_lost(d: &Drawing, version: Version) -> std::collections::BTreeMap<String, usize> {
    if version >= Version::R2007 {
        return Default::default();
    }
    let d = d.committed();
    match PROXIES_LOST.get() {
        Some(f) => f(&d, version),
        None => cadcraft_doc::foreign::proxies_dropped_before_2007(&d),
    }
}

/// COMPARE (drawing comparison).
pub mod compare;

/// Decode a raster image file (PNG, JPEG, BMP, TIFF) to pixels: installed by the app with the
/// image reader, a lower layer.
pub type ImageHook = fn(&[u8]) -> std::result::Result<cadcraft_doc::Raster, String>;

static IMAGE: OnceLock<ImageHook> = OnceLock::new();

pub fn set_image_decoder(h: ImageHook) {
    let _ = IMAGE.set(h);
}
pub fn image_decoder() -> Option<ImageHook> {
    IMAGE.get().copied()
}

/// What a delivered file is to the open drawing, for a host that stores the files itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The drawing's own file, written again.
    Save,
    /// A file the drawing keeps from now on: SAVEAS, or the first save of a drawing without one.
    SaveAs,
    /// A file beside the drawing, which keeps its own: exports, plots, WBLOCK, a saved image.
    Export,
}

impl Delivery {
    /// What saving a drawing whose own file is `own` to `path` with the command `cmd` delivers.
    #[cfg(any(test, target_arch = "wasm32"))]
    fn of_save(cmd: &str, own: Option<&str>, path: &str) -> Self {
        if !is_drawing_file(path) {
            Self::Export
        } else if cmd == "saveas" || own != Some(path) {
            Self::SaveAs
        } else {
            Self::Save
        }
    }
}

/// Hand finished file bytes to the user where there is no file system (the browser: a download).
/// Arguments: file name, MIME type, bytes, what the file is to the drawing. `Ok` only once the
/// delivery was actually started.
pub type DeliverHook = fn(&str, &str, &[u8], Delivery) -> std::result::Result<(), String>;

static DELIVER: OnceLock<DeliverHook> = OnceLock::new();

/// Install the host's file delivery (the web app: a browser download). Saving uses it on wasm;
/// anything else that produces a file on the web (plots) can use [`deliver`] too.
pub fn set_deliver(h: DeliverHook) {
    let _ = DELIVER.set(h);
}
pub fn deliver() -> Option<DeliverHook> {
    DELIVER.get().copied()
}

/// How a drawing file is written: its version (`None`: the drawing's own, `$ACADVER`), binary
/// instead of ASCII DXF, and Windows fonts for Linux ones ([`cadcraft_doc::Drawing::portable_fonts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveAs {
    pub version: Option<Version>,
    pub binary: bool,
    pub portable_fonts: bool,
}

/// Write a drawing with [`SaveAs`] options (installed by hosts whose writer supports them).
pub type WriteAsHook = fn(&Drawing, &str, &SaveAs) -> std::result::Result<Vec<u8>, String>;

static WRITE_AS: OnceLock<WriteAsHook> = OnceLock::new();

/// Install the host's writer for [`SaveAs`] options; saves that ask for none use [`IoHooks::write`].
pub fn set_write_as(h: WriteAsHook) {
    let _ = WRITE_AS.set(h);
}
pub fn write_as() -> Option<WriteAsHook> {
    WRITE_AS.get().copied()
}

/// The versions a drawing can be saved in, for messages ("2000, 2004, …, 2018").
fn version_list() -> String {
    Version::ALL.iter().map(|v| v.year()).collect::<Vec<_>>().join(", ")
}

/// The `version` and `binary` parameters of a save: a version is a year (2018 or "2018"), "R2018"
/// or an `$ACADVER` code ("AC1032").
pub(super) fn save_options(cmd: &str, p: &Value) -> Result<SaveAs> {
    let version = match p.get("version") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            let name: String = text.chars().take(40).collect();
            Some(Version::parse(&text).ok_or_else(|| bad(cmd, format!("unknown version `{name}` (use {})", version_list())))?)
        }
    };
    let binary = match p.get("binary") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`binary` must be true or false")),
    };
    let portable_fonts = match p.get("portableFonts") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`portableFonts` must be true or false")),
    };
    Ok(SaveAs { version, binary, portable_fonts })
}

/// Whether `path` names a DXF file (or has no extension, which saves as DXF).
fn is_dxf(path: &str) -> bool {
    Format::from_path(path) == Some(Format::Dxf)
}

/// `d` written to `path` with `opts`: an image, or a drawing file with no option set,
/// through [`IoHooks::write`] (with an image's notes, [`write_noted`]); a drawing file at a
/// chosen version or as binary DXF through the [`write_as`] hook.
fn write_bytes(d: &Drawing, cmd: &str, path: &str, opts: &SaveAs) -> Result<(Vec<u8>, Vec<String>)> {
    let hooks = io().ok_or_else(|| bad(cmd, "file formats are not available in this build"))?;
    if opts.binary && !is_dxf(path) {
        return Err(bad(cmd, "binary applies to DXF files only"));
    }
    let copy = (opts.portable_fonts && is_drawing_file(path)).then(|| Drawing { portable_fonts: true, ..d.clone() });
    let d = copy.as_ref().unwrap_or(d);
    // An image has no version: `write_as` would write the same bytes without the notes.
    let r = if !is_drawing_file(path) || (opts.version.is_none() && !opts.binary) {
        write_noted(hooks, d, path, ImageOptions::default())
    } else {
        let w = write_as().ok_or_else(|| bad(cmd, "saving at a chosen version or as binary DXF is not available in this build"))?;
        w(d, path, opts).map(|bytes| (bytes, drawing_support_note(d, path).into_iter().collect()))
    };
    r.map_err(|e| bad(cmd, e))
}

/// The drawing as saved from the tab `st` shows, when that differs from what it holds: `$TILEMODE`
/// is 0 on a layout and 1 on Model, the layout shown is the one in `*Paper_Space`, and its own
/// paper-space viewport (id 1) holds the view it is shown at, in the frame
/// (`center`/`width`/`height`) and in the view (`view_center`/`view_height`) alike, so a reader of
/// either gets it. That viewport is not drawn or plotted, and is left out of the
/// extents. A layout with none gets one, in the sheet's shape. A view that cannot be shown writes
/// nothing. Only the saved copy changes, not the open drawing; `None` when nothing does. In the
/// Block Editor it is the drawing outside it that is saved, with the tab it shows.
pub fn on_shown_tab(st: &crate::DocState) -> Option<Drawing> {
    use cadcraft_doc::{Common, EntityKind, Space, Viewport};
    // Inside the Block Editor a file is the drawing outside it: the host, with the tab it shows.
    let st = st.block_edit.as_ref().map_or(st, |b| &*b.host);
    let d = st.drawing();
    let layout = st.space.layout().and_then(|n| d.layouts.iter().find(|l| l.name == n).or_else(|| d.layout(n)));
    let tilemode = i64::from(layout.is_none());
    if layout.is_none() && d.header.i64("TILEMODE", 1) == tilemode {
        return None;
    }
    let mut c = (**d).clone();
    c.detach_floor();
    c.header.set_i64("TILEMODE", tilemode);
    let Some(l) = layout else { return Some(c) };
    c.active_layout = Some(l.name.clone());
    // The paper view, not the model view seen through an active viewport (`DocState::view`).
    let view = st.paper_view();
    // A layout whose view was never set (nothing to fit) has none to write.
    let has_view = st.views.iter().any(|(s, _)| *s == st.space);
    if !has_view || !(view.center.is_finite() && view.height.is_finite() && view.height > 0.0) {
        return Some(c);
    }
    let space = Space::Paper(l.name.clone());
    let old = l.entities.iter().find_map(|e| match &e.kind {
        EntityKind::Viewport(v) if v.is_sheet() => Some((e.handle, v.width, v.height)),
        _ => None,
    });
    let usable = |v: f64| v.is_finite() && v > 0.0;
    // The frame keeps its shape, or takes the sheet's.
    let shape = old.filter(|(_, w, h)| usable(*w) && usable(*h)).map(|(_, w, h)| w / h).filter(|r| usable(*r)).or_else(|| {
        let s = cadcraft_render::paper::sheet(d, &l.name)?;
        usable(s.size.x / s.size.y).then_some(s.size.x / s.size.y)
    });
    let width = view.height * shape.unwrap_or(1.0);
    if !usable(width) {
        return Some(c);
    }
    let set = |v: &mut Viewport| {
        v.center = cadcraft_geom::Vec3::new(view.center.x, view.center.y, v.center.z);
        v.width = width;
        v.height = view.height;
        v.view_center = view.center;
        v.view_height = view.height;
    };
    match old {
        Some((h, ..)) => {
            c.space_mut(&space)?.modify(h, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    set(v);
                }
            });
        }
        None => {
            let mut v = Viewport { id: 1, ..Viewport::default() };
            set(&mut v);
            c.add(&space, Common::default(), EntityKind::Viewport(v)).ok()?;
        }
    }
    Some(c)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("new", "New Drawing...", run_new)
            .menu(&["File", "New Drawing..."])
            .key("Cmd+N")
            .alias(&["qnew"])
            .params("{metric?: bool (default MEASUREINIT), template?: path to a .dwt/.dxf template (\".\" for none; default QNEWTEMPLATE)}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("open", "Open...", run_open)
            .menu(&["File", "Open..."])
            .key("Cmd+O")
            .params("{path} | {data: base64, name} → {index, entities?, warnings: what reading left out and a path already open as another index, saved_view: kept the file's view (ZOOMONOPEN=1 fits Model when possible), view_refused: too large to fit in a view}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("whohas", "Who Has", run_whohas)
            .params("{path?: a drawing file (default: the current drawing's)} → {path, holder: {user, host, instance, opened} | null}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("close", "Close", run_close).menu(&["File", "Close"]).key("Cmd+W").params("{index?, uid? (from document.list, checked before closing)} → {closed: the drawing's saved name (or its title when never saved), discarded: whether unsaved changes were lost}").noundo(),
        CommandSpec::new("closeall", "Close All", run_closeall).menu(&["File", "Close All"]).enabled(always).noundo(),
        CommandSpec::new("qsave", "Save", run_qsave_reporting).menu(&["File", "Save"]).key("Cmd+S").alias(&["save"]).params("{path?, overwrite?: bool}").noundo(),
        CommandSpec::new("saveas", "Save As...", run_saveas_reporting)
            .menu(&["File", "Save As..."])
            .key("Cmd+Shift+S")
            .params(
                "{path, version?: 2000|2004|2007|2010|2013|2018, binary?: bool, portableFonts?: bool (Windows fonts for Linux ones, in this file), overwrite?: bool}",
            )
            .noundo(),
        CommandSpec::new("document.switch", "Switch Drawing", run_switch).params("{index, uid? (from document.list, checked before switching)}").enabled(always).noundo(),
        CommandSpec::new("document.list", "List Drawings", run_document_list)
            .params("{} → {documents: [{index, uid, path, title, modified, current}]: pass both index and the opaque uid to close or document.switch to guard against reordered tabs or a different window}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("document.next", "Next Drawing", |s, _| run_cycle(s, true))
            .menu(&["Window", "Next Drawing"])
            .key(if cfg!(target_os = "macos") { "Ctrl+Tab" } else { "Cmd+Tab" })
            .params("{} → {index}: the open drawing after this one, the first after the last")
            .enabled(always)
            .noundo(),
        CommandSpec::new("document.prev", "Previous Drawing", |s, _| run_cycle(s, false))
            .menu(&["Window", "Previous Drawing"])
            .key(if cfg!(target_os = "macos") { "Ctrl+Shift+Tab" } else { "Cmd+Shift+Tab" })
            .params("{} → {index}: the open drawing before this one, the last before the first")
            .enabled(always)
            .noundo(),
        CommandSpec::new("document.bytes", "Drawing as bytes", run_bytes)
            .params("{format?: dxf, version?: 2000…2018, binary?: bool, portableFonts?: bool} → {data: base64, warnings?: room label or format notes}")
            .noundo(),
        CommandSpec::new("script", "Run Script...", run_script)
            .menu(&["Tools", "Run Script..."])
            .alias(&["scr"])
            .params("{path: script (.scr) file} | {text: the lines to run} | {data: base64} → {lines}")
            .noundo()
            .interactive(|_| Ok(Box::new(ScriptM))),
    ]
}

/// Keep valid UTF-8 verbatim, including any leading byte order mark. Older scripts and Lisp
/// files go through the same decoder as linked tables, but only their lines that aren't UTF-8:
/// one file can hold both, as when LISP appends to a Windows-1252 file.
pub fn decode_script(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.into();
    }
    if [b"\xff\xfe", b"\xfe\xff"].iter().any(|bom| bytes.starts_with(*bom)) {
        return craft_csv::decode_text(bytes).into();
    }
    let (bom, body) = bytes.strip_prefix(b"\xef\xbb\xbf").map_or(("", bytes), |body| ("\u{feff}", body));
    let lines = || body.split_inclusive(|b| *b == b'\n').map(|line| std::str::from_utf8(line).map_err(|_| line));
    // One call for all of the older lines, as the choice of code page needs all of their text. The
    // line break before them keeps a line from being taken for a byte order mark.
    let mut old = vec![b'\n'];
    lines().filter_map(std::result::Result::err).for_each(|line| old.extend_from_slice(line));
    let old = craft_csv::decode_text(&old);
    let mut old = old.split_inclusive('\n').skip(1);
    std::iter::once(bom).chain(lines().map(|line| line.unwrap_or_else(|_| old.next().unwrap_or_default()))).collect::<String>().into()
}

/// SCRIPT: run the lines of a `.scr` file, or the lines given as `text`, through
/// [`Session::script`] — the same execution the CLI, MCP and the control channel already use, now
/// reachable from the command line and menus.
fn run_script(s: &mut Session, p: &Value) -> Result<Value> {
    let text = if let Some(_path) = str_param(p, "path") {
        #[cfg(not(target_arch = "wasm32"))]
        let path = _path;
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::file_access::check_read(path).map_err(|e| bad("script", e))?;
            let bytes =
                crate::capped_read::read_capped(std::path::Path::new(path), MAX_SCRIPT_BYTES).map_err(|e| bad("script", format!("{path}: {e}")))?;
            decode_script(&bytes).into_owned()
        }
        #[cfg(target_arch = "wasm32")]
        return Err(bad("script", "paths are not available on the web; pass `text` or `data`"));
    } else if let Some(data) = str_param(p, "data") {
        let bytes = base64_decode(data).ok_or_else(|| bad("script", "invalid base64"))?;
        decode_script(&bytes).into_owned()
    } else if let Some(text) = str_param(p, "text") {
        text.to_string()
    } else {
        return Err(bad("script", "`path`, `text` or `data` (base64) is required"));
    };
    let lines = text.lines().count();
    s.script(&text)?;
    Ok(json!({ "lines": lines }))
}

/// SCRIPT typed at the command line or chosen from the menu: asks for the script file by name
/// (the prompt form; the menu item runs this same machine).
struct ScriptM;

impl Interactive for ScriptM {
    fn name(&self) -> &'static str {
        "SCRIPT"
    }
    fn prompt(&self, _: &Session) -> Prompt {
        Prompt::new("Enter name of script file", Accept::TEXT).quoted_name()
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel | Input::Enter) {
            return Ok(Step::Cancel);
        }
        let Input::Text(t) = i else { return Ok(Step::Continue) };
        let t = t.trim();
        if t.is_empty() {
            return Ok(Step::Cancel);
        }
        match run_script(s, &json!({ "path": t })) {
            Ok(_) => Ok(Step::Done),
            Err(EngineError::BadParams { msg, .. }) => {
                s.echo(msg);
                Ok(Step::Done)
            }
            Err(e) => Err(e),
        }
    }
}

fn run_new(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(r) = template::run_new(s, p)? {
        return Ok(r);
    }
    let metric = s.settings.measureinit;
    let i = s.new_drawing(bool_or(p, "metric", metric));
    Ok(json!({ "index": i, "title": s.docs.get(i).map(|d| d.title.clone()) }))
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}

/// A file read and decoded but not yet added to a [`Session`]. Reading is the slow part of OPEN and
/// needs no session, so a host can do it on a worker thread and hand the result to
/// [`finish_open`] on the thread that owns the session.
pub struct ReadFile {
    drawing: Drawing,
    binary_dxf: bool,
    name: String,
    path: Option<String>,
    disk: Option<crate::disk_stamp::DiskStamp>,
}

/// Read and decode `path` (the slow half of `OPEN {path}`). Needs no session; runs anywhere.
pub fn read_file(path: &std::path::Path) -> std::result::Result<ReadFile, String> {
    read_file_in(path, None)
}

/// [`read_file`], reporting its stages to `control` and stopping with an error ending in
/// [`OPEN_CANCELLED`] once `control` is cancelled. A read cancelled before its last check leaves
/// nothing behind: the folder searched for the drawing's fonts is added only after that check, so a
/// Cancel that comes later lets the read finish with the folder already added.
pub fn read_file_with(path: &std::path::Path, control: &ReadControl) -> std::result::Result<ReadFile, String> {
    read_file_in(path, Some(control))
}

/// [`read_file`] (`given` None: [`IoHooks::read`], as before #3830) or [`read_file_with`].
fn read_file_in(path: &std::path::Path, given: Option<&ReadControl>) -> std::result::Result<ReadFile, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let plain = ReadControl::default();
        let control = given.unwrap_or(&plain);
        let r = std::panic::catch_unwind(|| {
            let shown = path.display();
            // The session keeps paths as text; a name that isn't Unicode could never be saved back to.
            let Some(text_path) = path.to_str() else {
                return Err(bad("open", format!("{shown}: the file name is not valid Unicode, so CADCraft can't save back to it")));
            };
            crate::file_access::check_read(text_path).map_err(|e| bad("open", e))?;
            let cancelled = || bad("open", format!("{shown}: {OPEN_CANCELLED}"));
            let bytes = crate::capped_read::read_capped_with(path, MAX_DRAWING_BYTES, control).map_err(|e| {
                if control.cancelled() && e.kind() == std::io::ErrorKind::Interrupted { cancelled() } else { bad("open", format!("{shown}: {e}")) }
            })?;
            read_bytes_with(&bytes, text_path, Some(text_path.to_string()), given).map_err(|e| {
                if control.cancelled() {
                    return cancelled();
                }
                naming(e, text_path)
            })
        });
        match r {
            Ok(r) => r.map_err(|e| e.to_string()),
            Err(_) => Err(bad("open", format!("{}: the file could not be read", path.display())).to_string()),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path, given);
        Err(bad("open", "paths are not available on the web; pass `data`").to_string())
    }
}

/// Loads what the drawing at `i`, just opened, refers to: its XREFs, then its images. The spatial
/// index building since it opened measured it without them; where they changed what it measures it
/// is no longer used, and one is started with them (otherwise this starts nothing).
pub(super) fn load_referenced(s: &mut Session, i: usize) {
    super::blocks::xref::after_open(s, i);
    super::image::after_open(s, i);
    if let Some(st) = s.docs.get_mut(i) {
        // All OPEN routes, including the control channel, and RECOVER end here.
        // Only now do we know which views came from the file and which were fitted.
        if !opened_on_a_view(st) && !st.view_refused() {
            st.request_first_frame_fit();
        }
        if st.zoom_on_open && st.space != cadcraft_doc::Space::Model && st.open_model_view == crate::doc_state::OpenModelView::Fit {
            st.first_frame_fits.push(cadcraft_doc::Space::Model);
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = crate::spatial::warm(&st.doc);
    }
}

/// Add a [`read_file`] result to the session as the active drawing: the fast half of OPEN.
pub fn finish_open(s: &mut Session, f: ReadFile) -> Result<Value> {
    let ReadFile { drawing, binary_dxf, name, path, disk } = f;
    let i = add_read(s, drawing, binary_dxf, &name, path, disk);
    load_referenced(s, i);
    Ok(opened(s, i, true))
}

/// `e` with the file `name` in front of its message, unless the message names it. A format
/// reader's error ("no sections found") doesn't say which file it read: with several files opened
/// at once (a path, or the contents of a web upload), the alert for the failures has to say which
/// one failed.
fn naming(e: EngineError, name: &str) -> EngineError {
    match e {
        EngineError::BadParams { cmd, msg } if !msg.contains(name) => bad(&cmd, format!("{name}: {msg}")),
        e => e,
    }
}

/// Whether a drawing read from `bytes` has the file `path` as its own, which QSAVE writes again. A
/// file that isn't a drawing (an SVG, or a PDF whatever its name) was imported: the drawing has no
/// file yet, and QSAVE asks where to save instead of writing over the original.
pub fn keeps_file(path: &str, bytes: &[u8]) -> bool {
    is_drawing_file(path) && !super::exchange::is_pdf(bytes)
}

/// Parse a drawing's bytes, and search its folder for fonts where the automation roots allow.
/// A failure names the file `name`.
fn read_bytes(bytes: &[u8], name: &str, path: Option<String>) -> Result<ReadFile> {
    read_bytes_with(bytes, name, path, None).map_err(|e| naming(e, name))
}

/// [`read_bytes`] with a [`ReadControl`] (`given`), passed to the [`ControlledRead`] when one is
/// installed (which checks it before it starts) and checked after the format reader: a cancelled
/// read returns an error before the drawing's folder is added to the font search. Without a
/// control the format reader is [`IoHooks::read`], as before #3830.
fn read_bytes_with(bytes: &[u8], name: &str, path: Option<String>, given: Option<&ReadControl>) -> Result<ReadFile> {
    let plain = ReadControl::default();
    let control = given.unwrap_or(&plain);
    let drawing = match super::exchange::open_pdf(bytes) {
        Some(result) => result.map_err(|e| bad("open", e))?,
        None => match given.and(CONTROLLED_READ.get()) {
            Some(read) => read(bytes, name, control).map_err(|e| bad("open", e))?,
            None => {
                let hooks = io().ok_or_else(|| bad("open", "file formats are not available in this build"))?;
                (hooks.read)(bytes, name).map_err(|e| bad("open", e))?
            }
        },
    };
    if control.cancelled() {
        return Err(bad("open", OPEN_CANCELLED));
    }
    control.stage(ReadStage::Finishing);
    let path = path.filter(|p| keeps_file(p, bytes));
    // The SHX fonts its text styles name are looked for beside the drawing too.
    if let Some(dir) = path.as_deref().and_then(|p| std::path::Path::new(p).parent()) {
        // A bare file name is in the current folder.
        let dir = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        match crate::file_access::current() {
            None => cadcraft_fonts::shx::add_drawing_dir(&dir),
            // The folder holds no record of the roots, and a font's name there can be a link leading
            // out of them: the search asks the roots about each file before it opens one.
            Some(roots) => {
                let owner = format!("{:?}|{:?}", roots.read_roots(), roots.write_roots());
                let guard = std::sync::Arc::new(move |font: &std::path::Path| roots.check(font, crate::file_access::Access::Read).is_ok());
                cadcraft_fonts::shx::add_drawing_dir_guarded(&dir, &owner, guard);
            }
        }
    }
    let disk = path.as_ref().map(|_| crate::disk_stamp::DiskStamp::of(bytes));
    Ok(ReadFile { drawing, binary_dxf: craft_dxf::is_binary(bytes), name: name.to_string(), path, disk })
}

fn add_read(
    s: &mut Session,
    drawing: Drawing,
    binary_dxf: bool,
    name: &str,
    path: Option<String>,
    disk: Option<crate::disk_stamp::DiskStamp>,
) -> usize {
    let notes = drawing.read_notes.clone();
    let i = s.open_drawing(drawing, &file_name(name), path);
    if let Some(st) = s.docs.get_mut(i) {
        // QSAVE keeps a binary DXF binary.
        st.binary_dxf = binary_dxf;
        st.disk = disk;
    }
    // PROXYOBJECTSIMPORT: the custom objects of the file become their pictures as it opens, as ordinary
    // objects (1) or one block each (2).
    let how = match s.settings.proxy_objects_import {
        1 => Some(super::modify::ProxyAs::Objects),
        2 => Some(super::modify::ProxyAs::Blocks),
        _ => None,
    };
    // The model space the index build started by opening is measuring ([`Session::open_drawing`]).
    #[cfg(not(target_arch = "wasm32"))]
    let building = how.and_then(|_| s.docs.get(i)).map(|st| st.doc.model.clone());
    if let Some(how) = how
        && let Ok(n) = super::modify::explode_proxies(s, how)
        && n > 0
    {
        let into = if how == super::modify::ProxyAs::Blocks { "blocks" } else { "ordinary objects" };
        s.echo(format!("{n} proxy objects made into {into} (PROXYOBJECTSIMPORT)."));
    }
    // Changed by it, that model space is in no drawing: its build would only fill a cache slot.
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(building) = building
        && s.docs.get(i).is_none_or(|st| !st.doc.model.same_as(&building))
    {
        crate::spatial::forget_builds_of(&building);
    }
    for note in notes {
        s.echo(note);
    }
    i
}

pub(crate) fn open_bytes(s: &mut Session, bytes: &[u8], name: &str, path: Option<String>) -> Result<usize> {
    let ReadFile { drawing, binary_dxf, name, path, disk } = read_bytes(bytes, name, path)?;
    Ok(add_read(s, drawing, binary_dxf, &name, path, disk))
}

/// Whether drawing `st` opened on a view read from its file: the Model tab's saved view, or the
/// shown layout's sheet viewport. A fit made at open time is not one: it used the session's
/// canvas size, which is stale before the first canvas is shown, so a viewer fits it again on
/// its first frame, as for a Model tab with no saved view.
pub(crate) fn opened_on_a_view(st: &crate::DocState) -> bool {
    use crate::doc_state::OpenModelView;
    match &st.space {
        cadcraft_doc::Space::Model => matches!(st.open_model_view, OpenModelView::Saved | OpenModelView::Fallback),
        cadcraft_doc::Space::Paper(name) => st.doc.layout(name).is_some_and(|l| crate::view::sheet_view(l).is_some()),
    }
}

/// OPEN's reply: the drawing's index and what reading it left out.
fn opened(s: &Session, i: usize, entities: bool) -> Value {
    let d = s.docs.get(i).map(|st| &st.doc);
    let warnings = d.map(|d| d.read_notes.clone()).unwrap_or_default();
    // Opened on the view it was saved at: a viewer keeps it instead of fitting the extents.
    // On a layout tab: the sheet view it was saved at, which the UI's first zoom must not replace.
    let saved_view = s.docs.get(i).is_some_and(opened_on_a_view);
    // Too large to fit in a view (the command line said so): a viewer doesn't fit it again.
    let view_refused = s.docs.get(i).is_some_and(|st| st.view_refused());
    if entities {
        json!({ "index": i, "entities": d.map(|d| d.entity_count()), "warnings": warnings, "saved_view": saved_view, "view_refused": view_refused })
    } else {
        json!({ "index": i, "warnings": warnings, "saved_view": saved_view, "view_refused": view_refused })
    }
}

/// The index of a drawing this session already has open from `path`: the same text or the same
/// file once resolved, case-sensitive where the platform is (#4588).
#[cfg(not(target_arch = "wasm32"))]
fn already_open(s: &Session, path: &str, new_index: usize) -> Option<usize> {
    s.docs.iter().take(new_index).position(|st| st.path.as_deref().is_some_and(|p| same_file(p, path)))
}

/// An image-named link can replace a drawing. Check the same target as the atomic
/// writer without changing the encoder or making an export the active file.
#[cfg(not(target_arch = "wasm32"))]
fn destination_lock(path: &std::path::Path, own: Option<&str>) -> std::io::Result<Option<crate::drawlock::Holder>> {
    if is_drawing_file(path) {
        return crate::drawlock::holder_seen_by(path, own);
    }
    crate::file_access::check_read(path).map_err(std::io::Error::other)?;
    if let Some(target) = crate::atomic_write::resolve_symlink(path)?
        && is_drawing_file(&target)
    {
        return crate::drawlock::holder_seen_by(&target, own);
    }
    Ok(None)
}

/// Name the other instance holding the drawing (#4583). Opening adds this to the warnings.
/// An automated save includes it in the refusal unless the caller asked to overwrite.
#[cfg(not(target_arch = "wasm32"))]
fn lock_note(s: &Session, path: &str) -> Option<String> {
    let Ok(holder) = destination_lock(std::path::Path::new(path), s.lock_instance.as_deref()) else {
        return Some(format!("{path}: the drawing lock could not be checked."));
    };
    let h = holder?;
    if s.lock_instance.as_deref() == Some(h.instance.as_str()) {
        return None;
    }
    Some(format!("{path} is open in CADCraft by {}. Saving it here can overwrite their changes (or theirs yours).", h.describe()))
}

#[cfg(target_arch = "wasm32")]
fn lock_note(_s: &Session, _path: &str) -> Option<String> {
    None
}

/// Open a drawing from bounded regular-file bytes or base64 data and resolve its external references.
fn run_open(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(_path) = str_param(p, "path") {
        #[cfg(not(target_arch = "wasm32"))]
        let path = _path;
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::file_access::check_read(path).map_err(|e| bad("open", e))?;
            let bytes =
                crate::capped_read::read_capped(std::path::Path::new(path), MAX_DRAWING_BYTES).map_err(|e| bad("open", format!("{path}: {e}")))?;
            let i = open_bytes(s, &bytes, path, Some(path.to_string()))?;
            load_referenced(s, i);
            let mut r = opened(s, i, true);
            if let Some(note) = lock_note(s, path)
                && let Some(w) = r["warnings"].as_array_mut()
            {
                w.push(json!(note));
            }
            // Opening cancels a paused routine. Its handler may have closed a tab,
            // so look for other copies only after the new one has been appended.
            if let (Some(j), Some(w)) = (already_open(s, path, i), r["warnings"].as_array_mut()) {
                w.push(json!(format!("{path} is already open as index {j}; this is a second copy")));
            }
            return Ok(r);
        }
        #[cfg(target_arch = "wasm32")]
        return Err(bad("open", "paths are not available on the web; pass `data`"));
    }
    let data = str_param(p, "data").ok_or_else(|| bad("open", "`path` or `data` (base64) is required"))?;
    let bytes = base64_decode(data).ok_or_else(|| bad("open", "invalid base64"))?;
    let name = str_param(p, "name").unwrap_or("Drawing.dxf");
    let i = open_bytes(s, &bytes, name, None)?;
    load_referenced(s, i);
    Ok(opened(s, i, false))
}

/// WHOHAS: who has a drawing open, from its lock file ([`crate::drawlock`]): the current
/// drawing's, or the file `path`.
fn run_whohas(s: &mut Session, p: &Value) -> Result<Value> {
    // Left out (or null): the current drawing's file; anything but text is an error, not the
    // current drawing asked about by mistake.
    let path = match p.get("path") {
        None | Some(Value::Null) => s.state()?.path.clone().ok_or_else(|| bad("whohas", "the drawing has no file yet; pass `path`"))?,
        Some(Value::String(path)) => path.clone(),
        Some(_) => return Err(bad("whohas", "`path` must be a file path")),
    };
    // The web has no lock files to look at: an error, not "nobody has it open".
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err(bad("whohas", "drawing locks are not available on the web"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Under the automation roots, the lock beside a file outside them is not looked at.
        crate::file_access::check_read(&path).map_err(|e| bad("whohas", e))?;
        let Ok(holder) = crate::drawlock::holder_seen_by(std::path::Path::new(&path), s.lock_instance.as_deref()) else {
            s.echo(format!("The drawing lock for {} could not be checked.", file_name(&path)));
            return Ok(json!({ "path": path, "holder": null, "unavailable": true }));
        };
        let msg = match &holder {
            Some(h) => format!("{} is open by {}.", file_name(&path), h.describe()),
            None => format!("Nobody has {} open (no current lock).", file_name(&path)),
        };
        s.echo(msg);
        Ok(json!({ "path": path, "holder": holder }))
    }
}

/// A live client can reach a different session on its next request. The tab
/// counter starts over when a process or web page is loaded.
#[cfg(not(target_arch = "wasm32"))]
fn document_session() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static HOST: std::sync::LazyLock<String> = std::sync::LazyLock::new(crate::autosave::instance_id);
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{}:{}", *HOST, NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A web session has no process id or file locks. This opaque marker only
/// distinguishes selections between pages and reloads. It grants no authority.
#[cfg(target_arch = "wasm32")]
fn document_session() -> String {
    format!("web-{:016x}{:016x}", js_sys::Math::random().to_bits(), js_sys::Math::random().to_bits())
}

fn document_uid(s: &Session, uid: u64) -> String {
    let instance = s.document_session.get_or_init(document_session);
    format!("{instance}:{uid}")
}

/// A list index can name another drawing by the time a second request reaches the window.
/// Check the optional session identity before cancelling a command or changing the active tab.
fn document_index(s: &Session, cmd: &str, p: &Value, default: Option<usize>) -> Result<usize> {
    let index = match p.get("index") {
        None => default.ok_or_else(|| bad(cmd, "`index` is required"))?,
        Some(v) => v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "invalid drawing index"))?,
    };
    let st = s.docs.get(index).ok_or_else(|| bad(cmd, "no such drawing"))?;
    if p.get("uid").is_some_and(|v| *v != document_uid(s, st.uid)) {
        return Err(bad(cmd, "drawing identity does not match this index. Check document.list again."));
    }
    Ok(index)
}

/// Close the requested drawing (default active) and say which file and unsaved changes went with it.
fn run_close(s: &mut Session, p: &Value) -> Result<Value> {
    let i = document_index(s, "close", p, Some(s.active))?;
    let uid = s.docs[i].uid;
    // Cancelling a paused routine can run its error handler and save the drawing.
    // Refind the same tab, and report only edits still unsaved when it leaves.
    s.cancel();
    let i = s.docs.iter().position(|st| st.uid == uid).ok_or_else(|| bad("close", "the drawing is no longer open"))?;
    let st = s.docs.remove(i);
    let discarded = st.is_dirty();
    let closed = st.path.unwrap_or(st.title);
    s.lisp_forget_closed();
    // A drawing in the Block Editor keeps the drawing outside it too, to go back to.
    crate::spatial::forget_closed(s.docs.iter().flat_map(|doc| [&*doc.doc, &**doc.drawing()]));
    if i < s.active {
        // An earlier drawing went away: the active one shifted down by one.
        s.active -= 1;
    }
    if s.active >= s.docs.len() {
        s.active = s.docs.len().saturating_sub(1);
    }
    s.bump_doc_epoch();
    Ok(json!({ "closed": closed, "discarded": discarded }))
}

/// `document.list`: every open drawing with its index, path, title, unsaved changes and which is
/// current, so an agent can tell its copies apart (#4588).
fn run_document_list(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({ "documents": s.docs.iter().enumerate().map(|(i, st)| json!({
        "index": i, "uid": document_uid(s, st.uid), "path": st.path, "title": st.title, "modified": st.is_dirty(), "current": i == s.active
    })).collect::<Vec<_>>() }))
}

/// `closeall`: cancel the running command, remove every drawing, reset the active index to 0 and bump the document epoch.
fn run_closeall(s: &mut Session, _p: &Value) -> Result<Value> {
    s.cancel();
    s.docs.clear();
    s.lisp_forget_closed();
    crate::spatial::forget_closed([]);
    s.active = 0;
    s.bump_doc_epoch();
    ok()
}

pub(crate) fn save_to(s: &mut Session, path: &str, overwrite: bool) -> Result<(usize, Vec<String>)> {
    let opts = SaveAs { binary: s.state()?.binary_dxf && is_dxf(path), ..SaveAs::default() };
    save_as(s, "save", path, &opts, overwrite)
}

/// `overwrite`: allow replacing a changed drawing or one another instance has open.
fn overwrite_param(cmd: &str, p: &Value) -> Result<bool> {
    match p.get("overwrite") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, "`overwrite` must be true or false")),
    }
}

/// Refuse a `background` a save cannot honour: SAVEAS, QSAVE and `document.bytes` write an
/// image's page background white, and only EXPORT chooses it. A JSON null counts as absent.
fn refuse_background(cmd: &str, p: &Value) -> Result<()> {
    match p.get("background") {
        None | Some(Value::Null) => Ok(()),
        Some(_) => Err(bad(cmd, "`background` is not a save option; use EXPORT to write an SVG with a background")),
    }
}

/// Both callers have checked the requested path. An open tab may belong to a different
/// automation root, so check its path too before resolving aliases.
#[cfg(not(target_arch = "wasm32"))]
fn same_file(open: &str, requested: &str) -> bool {
    open == requested
        || (crate::file_access::check_read(open).is_ok()
            && matches!((std::fs::canonicalize(open), std::fs::canonicalize(requested)), (Ok(a), Ok(b)) if a == b))
}

/// What saving the active drawing to `path` would replace, before anything is written: whether the
/// drawing's own file still holds what was opened or last saved here. [`OnDisk::Same`] when there is
/// nothing to compare: another file, a file that is gone, not a drawing file, or a target the
/// automation roots refuse (the save refuses it first, [`check_disk`]). The drawing's own path is
/// resolved only where it may be read. A user's save asks with this; [`check_disk`] refuses with it.
///
/// [`OnDisk::Same`]: crate::disk_stamp::OnDisk::Same
pub fn on_disk(s: &Session, path: &str) -> crate::disk_stamp::OnDisk {
    use crate::disk_stamp::OnDisk;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Ok(st) = s.state() else { return OnDisk::Same };
        let Some(stamp) = st.disk else { return OnDisk::Same };
        if !is_drawing_file(path) || crate::file_access::check_write(path).is_err() {
            return OnDisk::Same;
        }
        if !st.path.as_deref().is_some_and(|own| same_file(own, path)) {
            return OnDisk::Same;
        }
        crate::disk_stamp::compare(std::path::Path::new(path), stamp, MAX_DRAWING_BYTES)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, path);
        OnDisk::Same
    }
}

/// Check the destination before preparing any bytes. The disk stamp protects the current
/// file. A fresh lock also protects a Save As destination this session has never opened.
/// An interactive save returns the lock note, while automation needs explicit consent.
fn check_disk(s: &Session, cmd: &str, path: &str, overwrite: bool) -> Result<Option<String>> {
    #[cfg(not(target_arch = "wasm32"))]
    crate::file_access::check_write(path).map_err(|e| bad(cmd, e))?;
    let lock = lock_note(s, path);
    if overwrite {
        return Ok(lock);
    }
    let reason = match on_disk(s, path) {
        crate::disk_stamp::OnDisk::Same if interactive_save(s) || lock.is_none() => return Ok(lock),
        crate::disk_stamp::OnDisk::Same => None,
        crate::disk_stamp::OnDisk::Changed => Some(format!("{path} changed on disk after it was opened: another program or person saved it.")),
        crate::disk_stamp::OnDisk::Unchecked(e) => {
            Some(format!("{path} may have changed on disk after it was opened: it could not be read to check ({e})."))
        }
    };
    let reasons = reason.into_iter().chain(lock).collect::<Vec<_>>().join(" ");
    Err(refuse_save(cmd, &reasons))
}

fn interactive_save(s: &Session) -> bool {
    // Agent input queued by the window keeps its automation roots on later frames.
    s.save_origin == crate::Origin::Person && !s.in_script && !s.program_input && crate::file_access::current().is_none()
}

fn refuse_save(cmd: &str, reasons: &str) -> EngineError {
    bad(
        cmd,
        format!("{reasons} Nothing was saved. Save under another name (saveas), reopen the file, or pass `overwrite: true` to replace it anyway."),
    )
}

/// REFCLOSE in the Block Editor can finish the edit on its copy alone. A drawing
/// file would then omit the changes still pending in the host.
pub fn check_save_refedit(state: &crate::DocState, writing_drawing: bool) -> std::result::Result<(), &'static str> {
    if state.doc.refedit.is_some() {
        return Err("A block reference is being edited in place: finish with REFCLOSE (Save or Discard) before saving.");
    }
    if writing_drawing && state.drawing().refedit.is_some() {
        return Err("REFCLOSE finished only in the Block Editor. Run BSAVE, then save the drawing again.");
    }
    Ok(())
}

/// Save to `path` with `opts`. A drawing file then keeps the version and binary choice: the
/// version goes into the drawing's `$ACADVER`, so later saves (QSAVE) write it again. Also an
/// image's notes ([`write_noted`]).
fn save_as(s: &mut Session, cmd: &str, path: &str, opts: &SaveAs, overwrite: bool) -> Result<(usize, Vec<String>)> {
    check_save_refedit(s.state()?, is_drawing_file(path)).map_err(|why| bad(cmd, why))?;
    let lock = check_disk(s, cmd, path, overwrite)?;
    // A saved drawing carries the folder's plot style tables its layouts use.
    if is_drawing_file(path) {
        let st = s.state_mut()?;
        let mut d = st.drawing().clone();
        if super::layout::keep_used_folder_copies(std::sync::Arc::make_mut(&mut d)) {
            *st.drawing_arc_mut() = d;
        }
    }
    refresh_output(s, path)?;
    let (bytes, mut notes) = if is_drawing_file(path) {
        let d = drawing_to_save(s)?;
        write_bytes(&d, cmd, path, opts)?
    } else {
        write_bytes(&s.state()?.shown_drawing(), cmd, path, opts)?
    };
    // Another window may have opened the destination while the writer was busy.
    // Recheck the sidecar before any backup or replacement, without reading the whole
    // drawing a second time. This is still an advisory check, not an exclusive lock.
    let latest = lock_note(s, path);
    if !overwrite
        && !interactive_save(s)
        && let Some(note) = &latest
    {
        return Err(refuse_save(cmd, note));
    }
    if let Some(note) = latest.or(lock) {
        notes.push(note);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let n = commit_save(s, path, &bytes, store)?;
    #[cfg(target_arch = "wasm32")]
    let n = {
        let delivery = Delivery::of_save(cmd, s.state()?.path.as_deref(), path);
        commit_save(s, path, &bytes, |path, bytes| store(path, bytes, delivery))?
    };
    if is_drawing_file(path) {
        let st = s.state_mut()?;
        st.binary_dxf = opts.binary;
        if let Some(v) = opts.version
            && st.drawing().header.get("ACADVER").and_then(cadcraft_doc::HVal::as_str) != Some(v.code())
        {
            std::sync::Arc::make_mut(st.drawing_arc_mut()).header.set_str("ACADVER", v.code());
            st.saved = st.drawing().clone();
        }
    }
    Ok((n, notes))
}

fn refresh_output(s: &mut Session, path: &str) -> Result<()> {
    if !is_drawing_file(path) {
        return update_room_labels(s);
    }
    let notes = super::blocks::roomtag::refresh(s.state_mut()?.drawing_arc_mut()).notes();
    notes.into_iter().for_each(|n| s.echo(n));
    Ok(())
}

/// Whether a drawing file can be written from the open drawing now. An edit still open in both
/// copies is left out of it, as before; one closed in the editor (even if another edit started
/// since) waits for BSAVE.
fn check_output_refedit(s: &Session) -> Result<std::result::Result<(), &'static str>> {
    let state = s.state()?;
    if let Some(host) = &state.drawing().refedit
        && s.doc()?.refedit.as_ref().is_none_or(|editor| editor.instance != host.instance)
    {
        return Ok(check_save_refedit(state, true));
    }
    Ok(Ok(()))
}

/// The drawing a drawing file is written from (outside the Block Editor's changes while it is
/// open), with its room labels up to date as [`save_as`] leaves them, and what to tell the user
/// about labels that lost their area or link. The session is left as it is: only the copy
/// returned has the labels brought up to date.
pub fn drawing_for_output(s: &Session) -> Result<(std::sync::Arc<Drawing>, Vec<String>)> {
    let state = s.state()?;
    check_output_refedit(s)?.map_err(|why| EngineError::Other(why.into()))?;
    let mut d = state.drawing().clone();
    let notes = super::blocks::roomtag::refresh(&mut d).notes();
    Ok((d, notes))
}

/// Refresh room labels before a command writes or copies their shown text, even inside a LISP routine.
pub(crate) fn update_room_labels(s: &mut Session) -> Result<()> {
    let notes = super::blocks::roomtag::refresh(&mut s.state_mut()?.doc).notes();
    notes.into_iter().for_each(|n| s.echo(n));
    Ok(())
}

/// The active drawing as a save writes it: on the tab shown ([`on_shown_tab`]), with the Model
/// tab's view as it is on screen as the view it is saved at (`$VIEWCTR`/`$VIEWSIZE`, which the
/// writer repeats in the first `*Active` VPORT record), so the file opens there again (#1602).
/// Saving used to write the view it was opened at, or the extents.
///
/// - From a layout or the Block Editor, the Model tab's view as it was left, never the sheet's, a
///   viewport's or the block's.
/// - With tiled viewports, the first tile's: the first record is the one a reader takes the view
///   from (and that tile opens current); the other tiles keep their records.
/// - A drawing that stores no view and still shows the one a new drawing starts with (made and
///   saved by a script, say) stays without: the writer then falls back to the extents.
///
/// Only the copy written carries the view. The open drawing is left alone, since the view is not
/// an edit: it stays clean or not as it was, and no undo step, LISP routine or running command sees
/// a change.
pub fn drawing_to_save(s: &Session) -> Result<std::sync::Arc<Drawing>> {
    drawing_to_save_with(s, SAVE_COPY_HOOK.get().copied())
}

fn drawing_to_save_with(s: &Session, hook: Option<SaveCopyHook>) -> Result<std::sync::Arc<Drawing>> {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let mut d = drawing_with_view(s)?;
    let Some(hook) = hook else { return Ok(d) };
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| {
        let copy = std::sync::Arc::make_mut(&mut d);
        // A clone shares handle allocation with undo snapshots. A file is a separate drawing.
        copy.detach_floor();
        hook(copy);
    })) {
        // The host may have changed the copy before panicking. Rebuild it only on failure.
        drop(d);
        // The host's panic payload may itself panic on drop. Don't drop a second one.
        if let Err(nested) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
            std::mem::forget(nested);
        }
        return drawing_with_view(s);
    }
    Ok(d)
}

fn drawing_with_view(s: &Session) -> Result<std::sync::Arc<Drawing>> {
    let st = s.state()?;
    // The tab shown is recorded too, so that the file reopens on it.
    let mut d = on_shown_tab(st).map_or_else(|| st.drawing().clone(), std::sync::Arc::new);
    let stored = d.header.saved_view();
    if let Some(v) = s.opening_view().filter(crate::view::usable_view)
        && stored != Some((v.center, v.height))
        && (stored.is_some() || !crate::view::is_start_view(&v))
    {
        std::sync::Arc::make_mut(&mut d).header.set_saved_view(v.center, v.height);
    }
    Ok(d)
}

/// Put saved bytes in the file at `path`. The file is replaced atomically
/// ([`crate::atomic_write`]: a fresh temporary file beside it, renamed over it), so a crash leaves either the old file or the new one, never a
/// truncated one. Saving over a drawing first keeps the previous file as `<name>.bak` (ISAVEBAK,
/// #540).
#[cfg(not(target_arch = "wasm32"))]
fn store(path: &str, bytes: &[u8]) -> Result<()> {
    crate::file_access::check_write(path).map_err(|e| bad("save", e))?;
    // A file in a folder still to be made has nothing to back up.
    if is_drawing_file(path) && crate::autosave::isavebak() && crate::atomic_write::missing_folder(std::path::Path::new(path)).is_none() {
        backup(std::path::Path::new(path))
            .map_err(|e| bad("save", format!("{path}: the backup copy could not be written ({e}); nothing was saved")))?;
    }
    // Exclusively create a fresh temporary file and rename it over `path`, so a planted
    // `<path>.cadcraft-tmp` symlink cannot redirect the write onto another file (CWE-59).
    crate::atomic_write::write_atomic_making_folders(std::path::Path::new(path), bytes).map_err(|e| bad("save", format!("{path}: {e}")))
}

/// No file system on the web: hand saved bytes to the host named after `path` ([`deliver`]).
#[cfg(target_arch = "wasm32")]
fn store(path: &str, bytes: &[u8], delivery: Delivery) -> Result<()> {
    let name = file_name(path);
    let deliver = deliver().ok_or_else(|| bad("save", "saving files is not available in this build; use document.bytes"))?;
    deliver(&name, "application/octet-stream", bytes, delivery).map_err(|e| bad("save", format!("{name}: {e}")))
}

/// The backup of the drawing file `path`, beside it. A DWG's is `<name>.bak`, as AutoCAD names it,
/// in the extension's letter case (`plan.DWG` to `plan.BAK`); any other drawing appends `.bak`
/// (`plan.dxf.bak`), so `plan.dwg` and `plan.dxf` in one folder never overwrite each other's backup.
pub fn backup_path(path: &std::path::Path) -> std::path::PathBuf {
    match path.extension().map(|e| e.to_string_lossy()) {
        Some(e) if e.eq_ignore_ascii_case("dwg") => path.with_extension(
            e.chars().zip("bak".chars()).map(|(d, b)| if d.is_ascii_uppercase() { b.to_ascii_uppercase() } else { b }).collect::<String>(),
        ),
        _ => {
            let mut name = path.as_os_str().to_os_string();
            name.push(".bak");
            name.into()
        }
    }
}

/// Whether `bytes` read as a DWG or a DXF (ASCII or binary) by their start: what a save keeps as
/// the backup. A file that doesn't (truncated, overwritten by another program) never replaces a
/// good `.bak`.
pub fn looks_like_drawing(bytes: &[u8]) -> bool {
    // DWG: a version tag like `AC1032` (R12 is `AC1009`).
    let dwg = bytes.len() >= 6 && bytes.starts_with(b"AC") && bytes[2..6].iter().all(|b| b.is_ascii_digit());
    if dwg || craft_dxf::is_binary(bytes) {
        return true;
    }
    // ASCII DXF: optional comments (999), then group 0 SECTION.
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    loop {
        match (lines.next(), lines.next()) {
            (Some("999"), Some(_)) => continue,
            (Some("0"), Some(v)) => return v.eq_ignore_ascii_case("SECTION"),
            _ => return false,
        }
    }
}

/// How much of a drawing's end [`looks_complete`] reads.
#[cfg(not(target_arch = "wasm32"))]
const TAIL_BYTES: u64 = 256;

/// Whether a drawing that [`looks_like_drawing`] (`head`, its first bytes, at least 256 of them
/// for a DWG) is whole, from its end (`tail`, its last bytes) and size `len`, without reading it
/// all: a DXF ends with `0`/`EOF` (a binary one with `EOF` and its NUL); a DWG reaches the end its
/// own header gives ([`dwg_complete`]). `None` when that can't be told (a 2007 DWG), so a file cut
/// off by a failed save or another program doesn't replace a good backup.
pub fn completeness(head: &[u8], tail: &[u8], len: u64) -> Option<bool> {
    let dwg = head.len() >= 6 && head.starts_with(b"AC") && head[2..6].iter().all(|b| b.is_ascii_digit());
    if dwg {
        // Too short for any DWG's header: cut off, not unknown.
        return if head.len() < 256 { Some(false) } else { dwg_complete(head, len) };
    }
    if craft_dxf::is_binary(head) {
        return Some(tail.ends_with(b"EOF\0"));
    }
    let text = String::from_utf8_lossy(tail);
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).rev();
    Some(matches!((lines.next(), lines.next()), (Some(last), Some("0")) if last.eq_ignore_ascii_case("EOF")))
}

/// [`completeness`] known to be whole.
pub fn looks_complete(head: &[u8], tail: &[u8], len: u64) -> bool {
    completeness(head, tail, len) != Some(false)
}

/// Whether a DWG of `len` bytes reaches the end its header gives (Open Design Specification for
/// .dwg files): from 2004 on, the copy of the file header that ends the file (its address is in
/// the encrypted header at 0x80, and the copy is 0x6C bytes); up to 2000, the end of every section
/// the locator records give. `None` for another layout (2007, or before R13).
fn dwg_complete(head: &[u8], len: u64) -> Option<bool> {
    let version = head.get(..6)?;
    match version {
        b"AC1018" | b"AC1024" | b"AC1027" | b"AC1032" => {
            // The header at 0x80 is XORed with the generator the specification gives.
            let enc = head.get(0x80..0x80 + 0x6C)?;
            let mut seed: u32 = 1;
            let h: Vec<u8> = enc
                .iter()
                .map(|b| {
                    seed = seed.wrapping_mul(0x343FD).wrapping_add(0x0026_9EC3);
                    b ^ (seed >> 16) as u8
                })
                .collect();
            if h.get(..12) != Some(&b"AcFssFcAJMB\0"[..]) {
                return Some(false);
            }
            let second = u64::from_le_bytes(h.get(0x34..0x3C)?.try_into().ok()?);
            Some(second >= 0x100 && second.checked_add(0x6C).is_some_and(|end| len >= end))
        }
        b"AC1012" | b"AC1014" | b"AC1015" => {
            let n = i32::from_le_bytes(head.get(0x15..0x19)?.try_into().ok()?);
            if !(1..=16).contains(&n) {
                return Some(false);
            }
            let mut end = 0u64;
            for i in 0..n as usize {
                let r = head.get(0x19 + i * 9..0x19 + i * 9 + 9)?;
                let seek = u64::from(u32::from_le_bytes(r.get(1..5)?.try_into().ok()?));
                let size = u64::from(u32::from_le_bytes(r.get(5..9)?.try_into().ok()?));
                end = end.max(seek + size);
            }
            Some(len >= end)
        }
        _ => None,
    }
}

/// A file's first bytes, last bytes and length, left positioned just after the first bytes.
#[cfg(not(target_arch = "wasm32"))]
fn ends(src: &mut std::fs::File) -> std::io::Result<(Vec<u8>, Vec<u8>, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut head = Vec::with_capacity(4096);
    (&mut *src).take(4096).read_to_end(&mut head)?;
    // Its end too (a DXF's EOF), then on from where the start left off for the copy.
    let len = src.metadata()?.len();
    let mut tail = Vec::new();
    src.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
    (&mut *src).take(TAIL_BYTES).read_to_end(&mut tail)?;
    src.seek(SeekFrom::Start(head.len() as u64))?;
    Ok((head, tail, len))
}

/// Whether saving replaces the `.bak` with this file. A file known to be cut off never replaces a
/// backup already there. One that can't be told (a 2007 DWG) does: it is most likely fine, and it
/// is about to be replaced. With no backup yet any file is kept, because the checks can be wrong
/// about a real file and this save replaces the only copy.
#[cfg(not(target_arch = "wasm32"))]
fn backup_replaced(head: &[u8], tail: &[u8], len: u64, backup_exists: bool) -> bool {
    (looks_like_drawing(head) && completeness(head, tail, len) != Some(false)) || (len > 0 && !backup_exists)
}

/// Whether a save over `path` now would leave the current file in its `.bak`, for a warning that
/// must not promise a backup the save won't write.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_keeps_current(path: &std::path::Path) -> bool {
    let Ok(mut src) = std::fs::File::open(path) else { return false };
    crate::autosave::isavebak() && ends(&mut src).is_ok_and(|(head, tail, len)| backup_replaced(&head, &tail, len, backup_path(path).exists()))
}

#[cfg(target_arch = "wasm32")]
pub fn save_keeps_current(_path: &std::path::Path) -> bool {
    false
}

/// The mode of a new backup: no more open than the drawing (`src_mode`, group `src_gid`) nor than the
/// `.bak` it replaces (`old`: mode and group). The backup keeps the old `.bak`'s group, so when that
/// differs from the drawing's group, its group bits are dropped and its other bits are capped by
/// the drawing's group bits: a member of the drawing's group must not gain access through `other`.
#[cfg(unix)]
fn backup_mode(src_mode: u32, src_gid: u32, old: Option<(u32, u32)>) -> u32 {
    let mut mode = src_mode & 0o777;
    if let Some((old_mode, old_gid)) = old {
        mode &= old_mode;
        if old_gid != src_gid {
            mode = without_group(src_mode, mode);
        }
    }
    mode
}

/// `mode` for a backup that is not in the drawing's group: no group bits, and `other` capped by the
/// drawing's group bits (`src_mode`).
#[cfg(unix)]
fn without_group(src_mode: u32, mode: u32) -> u32 {
    (mode & !0o070) & (!0o007 | ((src_mode & 0o070) >> 3))
}

/// A first backup is created in the process's (or folder's) group, not the drawing's: move it to the
/// drawing's group before any data is written, else drop its group bits ([`without_group`]).
#[cfg(unix)]
fn adopt_source_group(out: &std::fs::File, src: &std::fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
    if out.metadata()?.gid() == src.gid() || fchown(out, None, Some(src.gid())).is_ok() {
        return Ok(());
    }
    out.set_permissions(std::fs::Permissions::from_mode(without_group(src.mode(), src.mode() & 0o777)))
}

/// Before `path` is replaced: copy it to its `.bak`, streamed and written atomically too
/// ([`crate::atomic_write::write_atomic_with`]). Nothing
/// to keep when there is no file yet. A file that doesn't look like a drawing
/// ([`looks_like_drawing`]) is not backed up, and the `.bak` already there is left alone.
/// Returns whether the backup was written. Also used for an xref REFEDIT writes back.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn backup(path: &std::path::Path) -> std::io::Result<bool> {
    let mut src = match std::fs::File::open(path) {
        Ok(f) if f.metadata()?.is_file() => f,
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let (head, tail, len) = ends(&mut src)?;
    let bak = backup_path(path);
    // Whether the .bak name is taken is asked without following a link there: a link leading out of
    // the roots (or to another computer) isn't looked at.
    if !backup_replaced(&head, &tail, len, std::fs::symlink_metadata(&bak).is_ok()) {
        log::warn!("save: {} doesn't look like a whole drawing; its backup is left as it was", path.display());
        return Ok(false);
    }
    // The backup is no more readable than the drawing, nor than the .bak it replaces (a private
    // 0600 drawing or .bak stays private). The mode is set as the new file is created, so a
    // failed write leaves the old .bak as it was; a symlink at the .bak is replaced, never
    // written through.
    #[cfg(unix)]
    let source_metadata = src.metadata()?;
    #[cfg(unix)]
    let first_backup = std::cell::Cell::new(false);
    #[cfg(unix)]
    let permissions = || {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let old = std::fs::symlink_metadata(&bak).ok().filter(|m| m.is_file());
        first_backup.set(old.is_none());
        Ok(Some(std::fs::Permissions::from_mode(backup_mode(source_metadata.mode(), source_metadata.gid(), old.map(|m| (m.mode(), m.gid()))))))
    };
    #[cfg(not(unix))]
    let permissions = || Ok(None);
    crate::atomic_write::write_atomic_with_permissions(&bak, permissions, |out| {
        #[cfg(unix)]
        if first_backup.get() {
            adopt_source_group(out, &source_metadata)?;
        }
        std::io::Write::write_all(out, &head)?;
        std::io::copy(&mut src, out).map(|_| ())
    })?;
    Ok(true)
}

/// Store the bytes, then mark the drawing saved under `path`. If storing fails the drawing keeps
/// its unsaved changes, file name and title. On the web a started download counts as saved: the
/// browser owns the file from there (we can't see whether the user keeps it), and the name stays so
/// a later QSAVE downloads the drawing again under it. An image or PDF export (SVG, PNG, JPEG, PDF) only
/// stores the file: the drawing keeps its name, title and unsaved changes, so closing still asks.
fn commit_save(s: &mut Session, path: &str, bytes: &[u8], store: impl FnOnce(&str, &[u8]) -> Result<()>) -> Result<usize> {
    s.state()?;
    store(path, bytes)?;
    if !is_drawing_file(path) {
        return Ok(bytes.len());
    }
    let st = s.state_mut()?;
    st.saved = st.drawing().clone();
    st.path = Some(path.to_string());
    #[cfg(not(target_arch = "wasm32"))]
    {
        st.lock_target = OnceLock::from(crate::drawlock::target(std::path::Path::new(path)));
    }
    st.title = file_name(path);
    st.disk = Some(crate::disk_stamp::DiskStamp::of(bytes));
    // A BEgin group still open when the drawing is saved ends there.
    st.end_undo_group();
    Ok(bytes.len())
}

/// The save result; on the web it also names the file the browser downloaded.
fn saved(path: &str, bytes: usize) -> Value {
    let mut r = json!({ "path": path, "bytes": bytes });
    if cfg!(target_arch = "wasm32") {
        r["download"] = json!(file_name(path));
    }
    r
}

/// Only an omitted destination means the caller wants to save the active file in place.
fn save_path(p: &Value) -> std::result::Result<Option<&str>, &'static str> {
    if !p.is_null() && !p.is_object() {
        return Err("Expected an object with an optional file path");
    }
    match p.get("path") {
        Some(Value::String(path)) if !path.trim().is_empty() => Ok(Some(path)),
        Some(_) => Err("`path` must be a non-empty file path. Omit it to save in place."),
        None => Ok(None),
    }
}

/// Pick the command behind `app.save` for both the headless and window control channels.
pub fn app_save_command(p: &Value) -> std::result::Result<&'static str, &'static str> {
    match save_path(p)? {
        Some(_) => Ok("saveas"),
        None if ["version", "binary", "portableFonts"].iter().any(|k| p.get(k).is_some_and(|v| !v.is_null())) => {
            Err("`version`, `binary` and `portableFonts` need a `path` (Save As)")
        }
        None => Ok("qsave"),
    }
}

fn run_save(s: &mut Session, p: &Value) -> Result<Value> {
    refuse_background("qsave", p)?;
    let path = match save_path(p).map_err(|why| bad("qsave", why))? {
        Some(p) => p.to_string(),
        None => s.state()?.path.clone().ok_or_else(|| bad("qsave", "drawing has no file name yet; use saveas {path}"))?,
    };
    let (n, notes) = save_to(s, &path, overwrite_param("qsave", p)?)?;
    let mut r = saved(&path, n);
    report_notes(s, &mut r, notes);
    Ok(r)
}

fn run_saveas(s: &mut Session, p: &Value) -> Result<Value> {
    refuse_background("saveas", p)?;
    let path = str_param(p, "path").ok_or_else(|| bad("saveas", "`path` is required"))?.to_string();
    let opts = save_options("saveas", p)?;
    let (n, notes) = save_as(s, "saveas", &path, &opts, overwrite_param("saveas", p)?)?;
    let mut r = saved(&path, n);
    report_notes(s, &mut r, notes);
    if is_drawing_file(&path) {
        r["version"] = json!(opts.version.unwrap_or_else(|| drawing_version(s, &path)).year());
        r["binary"] = json!(opts.binary);
        r["portableFonts"] = json!(opts.portable_fonts);
    }
    Ok(r)
}

/// The version a drawing is saved in at `path` when none is asked for: its `$ACADVER` (2018 by
/// default), and for DWG at least 2004 (the io layer's rule: R2000 DWG has no true colours).
pub fn drawing_version(s: &Session, path: &str) -> Version {
    let v = s.try_state().and_then(|st| acadver(st.drawing())).unwrap_or_default();
    if is_dxf(path) { v } else { v.max(Version::R2004) }
}

/// The version `d` is saved in at `path` when none is asked for, as [`drawing_version`] says for
/// the active drawing.
pub fn own_version(d: &Drawing, path: &str) -> Version {
    let v = acadver(d).unwrap_or_default();
    if is_dxf(path) { v } else { v.max(Version::R2004) }
}

/// The version `d`'s `$ACADVER` names.
fn acadver(d: &Drawing) -> Option<Version> {
    d.header.get("ACADVER").and_then(cadcraft_doc::HVal::as_str).and_then(Version::for_acadver)
}

/// `document.switch index`: require the index, cancel the running command, activate that drawing and bump the epoch even if it was already active (screenshot identity).
fn run_switch(s: &mut Session, p: &Value) -> Result<Value> {
    let i = document_index(s, "document.switch", p, None)?;
    let uid = s.docs[i].uid;
    s.cancel();
    if s.docs.get(i).is_none_or(|st| st.uid != uid) {
        return Err(bad("document.switch", "The drawing moved or closed during cancellation. Check document.list again."));
    }
    s.active = i;
    // Bump even when `i` is already active. This is intentionally conservative: the command
    // cancels the active command, and a screenshot client can only see observed state, not
    // whether the switch was a no-op. Rejecting an outstanding capture is safer than returning
    // an image whose queueing identity the client cannot distinguish from a real switch.
    s.bump_doc_epoch();
    ok()
}

/// `document.next` and `document.prev`: switch to the neighbouring open drawing, wrapping round at either end. With one drawing open nothing changes.
fn run_cycle(s: &mut Session, forward: bool) -> Result<Value> {
    let count = s.docs.len();
    if count < 2 {
        return Ok(json!({ "index": s.active }));
    }
    let i = if forward { (s.active + 1) % count } else { (s.active + count - 1) % count };
    run_switch(s, &json!({ "index": i }))?;
    Ok(json!({ "index": i }))
}

fn bytes_name(p: &Value) -> String {
    let fmt = str_param(p, "format").unwrap_or("dxf");
    format!("drawing.{fmt}")
}

/// Whether `document.bytes` serializes a drawing snapshot.
pub(crate) fn bytes_for_drawing(p: &Value) -> bool {
    is_drawing_file(bytes_name(p))
}

fn run_bytes(s: &mut Session, p: &Value) -> Result<Value> {
    refuse_background("document.bytes", p)?;
    let opts = save_options("document.bytes", p)?;
    let name = bytes_name(p);
    let version = opts.version.unwrap_or_else(|| drawing_version(s, &name));
    // Refresh the host snapshot for a drawing file. Images still render what is shown.
    let (d, label_notes) = if is_drawing_file(&name) {
        // A drawing file is the drawing outside the Block Editor. It records the tab shown, as a
        // save does.
        check_output_refedit(s)?.map_err(|why| bad("document.bytes", why))?;
        let state = s.state()?;
        let mut d = on_shown_tab(state).map_or_else(|| state.drawing().clone(), std::sync::Arc::new);
        let notes = super::blocks::roomtag::refresh(&mut d).notes();
        (d, notes)
    } else {
        update_room_labels(s)?;
        (s.state()?.shown_drawing(), Vec::new())
    };
    let (bytes, notes) = write_bytes(&d, "document.bytes", &name, &opts)?;
    let mut r = json!({ "data": base64_encode(&bytes), "bytes": bytes.len() });
    report_notes(s, &mut r, notes);
    report_notes(s, &mut r, label_notes);
    if drops_unknown(&name) {
        report_not_saved(s, &mut r, &not_saved_as(&d, version));
        report_dwg_notes(s, &mut r, dwg_notes(&d, version));
    } else if is_dxf_file(&name) {
        report_lost(s, &mut r, "drawing.dxf", version, &dxf_lost(&d, version));
    }
    Ok(r)
}

/// Solid modeler entities whose ACIS geometry a file of AutoCAD 2013 and later keeps in its data
/// store section, which is written back with the drawing (`Foreign::data_store`).
const MODELER_TYPES: [&str; 3] = ["3DSOLID", "REGION", "BODY"];

/// Entity types CADCraft doesn't model that the DWG bridge writes all the same: acadrust reads
/// them from our DXF into entities of its own and writes them to DWG of every version we save,
/// an OLE object with its frame and its embedded object's bytes unchanged, and Express Tools
/// arc-aligned text (its proxy graphics are not kept, storytold/acadrust#33). Matched exactly:
/// the bridge gets the type as stored, and acadrust knows only this spelling of it.
const DWG_WRITES: [&str; 2] = ["OLE2FRAME", "ARCALIGNEDTEXT"];

/// Entities a DWG file saved as `version` doesn't keep: those of object types CADCraft doesn't model
/// (3DSOLID, MULTILEADER… read from other programs' files and kept in the drawing, but
/// not written), counted by DXF type across model space, layouts and block definitions. From 2013 on, a 3D solid, region or body the data
/// store has a record for keeps its geometry and is not counted; neither are [`DWG_WRITES`], nor
/// another program's proxy entity whose class the file names, from 2013 on: the DWG writes it
/// with that class. Before 2013 the pinned bridge leaves it out, so it is counted then; when
/// its group 91 names no class of the file, the DWG leaves the proxy out at every version.
pub fn not_saved_as(d: &Drawing, version: Version) -> std::collections::BTreeMap<String, usize> {
    let mut out: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let stored = if version >= Version::R2013 { d.foreign.data_store_entities() } else { Default::default() };
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    for e in stores.flat_map(|s| s.iter()) {
        if let cadcraft_doc::EntityKind::Unknown(u) = &e.kind {
            // A DWG before 2013 keeps a solid's SAT text of ACIS 7.0 and later; from 2013 the geometry
            // has to be in the data store, and SAT text alone is lost. Older SAT (ACIS 4.0, as ZWCAD
            // writes to DXF 2000) reaches the DWG without usable geometry: ZWCAD 2025 opens such a
            // solid as a proxy or an empty body (#2334).
            if MODELER_TYPES.iter().any(|t| u.dxf_type.eq_ignore_ascii_case(t))
                && (stored.contains(&e.handle) || (version < Version::R2013 && cadcraft_doc::foreign::sat_version(&u.tags).is_some_and(|v| v >= 700)))
            {
                continue;
            }
            if DWG_WRITES.contains(&u.dxf_type.as_str()) {
                continue;
            }
            if version >= Version::R2013 && u.dxf_type.eq_ignore_ascii_case("ACAD_PROXY_ENTITY") && d.foreign.proxy_class(&u.tags).is_some() {
                continue;
            }
            let n = out.entry(u.dxf_type.clone()).or_insert(0);
            *n = n.saturating_add(1);
        }
    }
    // Another program's proxy objects (in the OBJECTS section) follow the same rule as its proxy
    // entities: kept with a nameable class from 2013, left out (and counted) when their class
    // can't be named, and counted before 2013 while the pinned bridge still drops them there.
    for o in d.foreign.objects.iter().filter(|o| o.kind.eq_ignore_ascii_case("ACAD_PROXY_OBJECT")) {
        if version < Version::R2013 || d.foreign.proxy_class(&o.tags).is_none() {
            let n = out.entry("ACAD_PROXY_OBJECT".to_string()).or_insert(0);
            *n = n.saturating_add(1);
        }
    }
    if let Some(compatibility) = DWG_COMPAT_LOST.get() {
        for (kind, count) in compatibility(d, version) {
            let total = out.entry(kind).or_default();
            *total = total.saturating_add(count);
        }
    }
    out
}

/// The command-line warning for [`not_saved_as`] entities, or `None` when the file keeps everything.
pub fn not_saved_message(lost: &std::collections::BTreeMap<String, usize>) -> Option<String> {
    if lost.is_empty() {
        return None;
    }
    let list: Vec<String> = lost.iter().map(|(t, n)| format!("{n} {t}")).collect();
    Some(format!(
        "Not saved in the DWG file (its writer can't write these object types yet; DXF keeps them, solids only when saved as 2010 or earlier): {}",
        list.join(", ")
    ))
}

/// What saving the active drawing to `path` would leave out, before anything is written: empty
/// when the format keeps everything. The interactive save asks with this; [`save_reporting`]
/// reports the same list afterwards to callers that never get a dialog.
pub fn loss_on_save(s: &Session, path: &str) -> std::collections::BTreeMap<String, usize> {
    let version = drawing_version(s, path);
    if is_dxf_file(path) {
        let mut lost = host_dxf_lost(s, version);
        // The lock-position flag is reported in notSaved and on the command line, but does not
        // ask the interactive "will remove content" question: -ATTDEF locks by default and
        // INSERT copies the lock, so the dialog would interrupt common QSAVEs (#4584 review).
        lost.remove("attribute lock position");
        return lost;
    }
    if !drops_unknown(path) {
        return Default::default();
    }
    host_dwg_lost(s, version)
}

/// What a DWG of `version` leaves out of the drawing a save writes: the host while the Block
/// Editor is open ([`not_saved_as`]).
fn host_dwg_lost(s: &Session, version: Version) -> std::collections::BTreeMap<String, usize> {
    s.try_state().map(|st| not_saved_as(st.drawing(), version)).unwrap_or_default()
}

/// What a DXF of `version` leaves out of the drawing a save writes: the host while the Block
/// Editor is open ([`dxf_lost`]).
fn host_dxf_lost(s: &Session, version: Version) -> std::collections::BTreeMap<String, usize> {
    s.try_state().map(|st| dxf_lost(st.drawing(), version)).unwrap_or_default()
}

/// What a DXF of `version` leaves out of `d`: solid modeler entities whose ACIS geometry that
/// version has no place for (#2334: SAT text alone from 2013, data store geometry alone before),
/// before 2007 proxies whose strings it can't hold, with the objects that go with them (#3229),
/// and from 2013 visual styles that came in the layout of an earlier file (#4785). The first two
/// never name the same record: a solid lost before 2013 is lost in 2007 too.
fn dxf_lost(d: &Drawing, version: Version) -> std::collections::BTreeMap<String, usize> {
    let mut lost = cadcraft_doc::foreign::acis_dropped(d, version >= Version::R2013);
    let styles = DXF_COMPAT_LOST.get().map(|f| f(d, version)).unwrap_or_default();
    for (kind, n) in proxies_lost(d, version).into_iter().chain(styles) {
        let m = lost.entry(kind).or_insert(0);
        *m = m.saturating_add(n);
    }
    // The lock-position flag of attributes (DXF group 280) exists only from 2007 (#4584).
    // Count the committed drawing: a REFEDIT's working copies are not what the save writes.
    if version < Version::R2007 {
        let n = lock_position_attribs(&d.committed());
        if n > 0 {
            lost.insert("attribute lock position".into(), n);
        }
    }
    lost
}

/// Attributes whose lock-position flag a DXF before 2007 cannot hold (#4584): the references'
/// ATTRIBs and the definitions' ATTDEFs the save writes — xref blocks stay in their own file.
fn lock_position_attribs(d: &Drawing) -> usize {
    let count = |e: &cadcraft_doc::Entity| match &e.kind {
        cadcraft_doc::EntityKind::Insert(i) => i.attribs.iter().filter(|a| a.modes.lock_position).count(),
        cadcraft_doc::EntityKind::AttDef(a) => usize::from(a.modes.lock_position),
        _ => 0,
    };
    d.model.iter().map(|e| count(e)).sum::<usize>()
        + d.layouts.iter().map(|l| l.entities.iter().map(|e| count(e)).sum::<usize>()).sum::<usize>()
        + d.blocks
            .values()
            .filter(|b| b.xref_path.is_none() && !b.name.contains('|'))
            .map(|b| b.entities.iter().map(|e| count(e)).sum::<usize>())
            .sum::<usize>()
}

/// What a file at `path` leaves out of `d`, written at `version`: empty when it keeps everything.
/// While REFEDIT is open the file is written without its working copies, so they don't count.
pub(crate) fn lost_writing(d: &Drawing, path: &str, version: Version) -> std::collections::BTreeMap<String, usize> {
    let d = &*d.committed();
    if !is_dxf_file(path) {
        return if drops_unknown(path) { not_saved_as(d, version) } else { Default::default() };
    }
    dxf_lost(d, version)
}

/// Report what the file `path`, just written from the active document (what EXPORT writes: the
/// block while the Block Editor is open) at version `asked` (else its own), left out.
pub(super) fn report_loss(s: &mut Session, r: &mut Value, d: &Drawing, path: &str, asked: Option<Version>) {
    let version = asked.unwrap_or_else(|| own_version(d, path));
    let lost = lost_writing(d, path, version);
    let notes = if drops_unknown(path) { dwg_notes(d, version) } else { Vec::new() };
    report_lost(s, r, path, version, &lost);
    report_dwg_notes(s, r, notes);
}

/// Say on the command line what the file `path`, written at `version`, couldn't keep (`lost`),
/// in the words for that kind of file, and list it in the result's `notSaved`.
pub(crate) fn report_lost(s: &mut Session, r: &mut Value, path: &str, version: Version, lost: &std::collections::BTreeMap<String, usize>) {
    match lost_message(path, version, lost) {
        Some(msg) => s.echo(msg),
        None => return,
    }
    if let Some(o) = r.as_object_mut() {
        o.insert("notSaved".into(), json!(lost));
    }
}

/// The warning for what a DXF or DWG file at `path` leaves out of `d`, written at the drawing's own
/// version, or `None` when it keeps everything. For callers that write the file themselves (the CLI).
pub fn left_out_message(d: &Drawing, path: &str) -> Option<String> {
    let version = own_version(d, path);
    lost_message(path, version, &lost_writing(d, path, version))
}

/// The command-line warning for what a file at `path` written at `version` left out, or `None`
/// when it kept everything.
pub(crate) fn lost_message(path: &str, version: Version, lost: &std::collections::BTreeMap<String, usize>) -> Option<String> {
    if !is_dxf_file(path) {
        return not_saved_message(lost);
    }
    if lost.is_empty() {
        return None;
    }
    // Solids (#2334) and, before 2007, proxies and what goes with them (#3229) or, from 2013, visual
    // styles (#4785), each with its reason.
    let list = |solids: bool| -> Vec<String> {
        lost.iter()
            .filter(|(t, _)| t.as_str() != "attribute lock position")
            .filter(|(t, _)| MODELER_TYPES.iter().any(|m| t.eq_ignore_ascii_case(m)) == solids)
            .map(|(t, n)| format!("{n} {t}"))
            .collect()
    };
    let mut parts = Vec::new();
    let solids = list(true);
    if !solids.is_empty() {
        let why = if version >= Version::R2013 {
            "2013 and later keep ACIS geometry in a data store these entities have no record in; save as 2010 or earlier to keep them"
        } else {
            "2010 and earlier have no data store, where these entities keep their ACIS geometry; save as 2013 or later to keep them"
        };
        parts.push(format!("Not saved in the DXF file ({why}): {}", solids.join(", ")));
    }
    let others = list(false);
    if !others.is_empty() {
        let why = if version >= Version::R2013 {
            "visual styles in the layout of 2010 and earlier files, and the objects that go with them; views open in the default style; save as 2010 or earlier to keep them"
        } else {
            "proxies that keep their strings apart from their data, which DXF before 2007 can't hold, and the objects that go with them; save as 2007 or later to keep them"
        };
        parts.push(format!("Not saved in the DXF file ({why}): {}", others.join(", ")));
    }
    if let Some(n) = lost.get("attribute lock position") {
        parts.push(format!("Not saved in the DXF file (the lock-position flag of attributes exists only in 2007 and later; save as 2007 or later to keep it): {n} attribute lock position"));
    }
    Some(parts.join(" "))
}

/// Whether saving to `path` leaves out the entities [`not_saved_as`] counts: DWG does (the DWG
/// bridge drops types it doesn't know); DXF writes them back as read.
pub fn drops_unknown(path: impl AsRef<std::path::Path>) -> bool {
    Format::from_path(path).is_some_and(Format::drops_unknown)
}

/// Whether `path` is saved as a drawing (DXF, DWG) rather than exported as an image.
fn is_drawing_file(path: impl AsRef<std::path::Path>) -> bool {
    Format::from_path(path).is_some_and(Format::is_drawing)
}

/// Whether `path` is a DXF file.
fn is_dxf_file(path: impl AsRef<std::path::Path>) -> bool {
    Format::from_path(path) == Some(Format::Dxf)
}

/// The folder a write to `path` has to create, asked before writing so it can be reported after.
/// The web has no folders.
pub(super) fn new_folder(path: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Inspect the destination's parents only where the write itself can go.
        crate::file_access::check_write(path).ok()?;
        crate::atomic_write::missing_folder(std::path::Path::new(path)).map(|f| f.display().to_string())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

/// Say on the command line that the file went into a folder that didn't exist, so a mistyped path
/// is noticed, and name the folder in the result's `createdFolder`.
pub(super) fn report_new_folder(s: &mut Session, r: &mut Value, folder: Option<String>) {
    let Some(folder) = folder else { return };
    s.echo(format!("Created the folder {folder}, which did not exist. Check the path if you did not mean to."));
    if let Some(o) = r.as_object_mut() {
        o.insert("createdFolder".into(), json!(folder));
    }
}

/// Say on the command line what the file couldn't keep, and list it in the result's `notSaved`.
pub(super) fn report_not_saved(s: &mut Session, r: &mut Value, lost: &std::collections::BTreeMap<String, usize>) {
    let Some(msg) = not_saved_message(lost) else { return };
    s.echo(msg);
    if let Some(o) = r.as_object_mut() {
        o.insert("notSaved".into(), json!(lost));
    }
}

/// Save, then report the entities the file couldn't keep (nothing is dropped silently).
fn save_reporting(s: &mut Session, p: &Value, run: fn(&mut Session, &Value) -> Result<Value>, asked: Option<Version>) -> Result<Value> {
    // What the file will hold depends on the version it is saved as (the data store from 2013).
    // QSAVE takes no `version` and keeps the drawing's own; SAVEAS writes the one asked for.
    let path = str_param(p, "path").map(str::to_string).or_else(|| s.try_state().and_then(|st| st.path.clone())).unwrap_or_default();
    let version = asked.unwrap_or_else(|| drawing_version(s, &path));
    let lost = host_dwg_lost(s, version);
    let folder = new_folder(&path);
    let mut r = run(s, p)?;
    report_new_folder(s, &mut r, folder);
    if r.get("path").and_then(Value::as_str).is_some_and(drops_unknown) {
        report_not_saved(s, &mut r, &lost);
        let notes = s.try_state().map(|st| dwg_notes(st.drawing(), version)).unwrap_or_default();
        report_dwg_notes(s, &mut r, notes);
    } else if r.get("path").and_then(Value::as_str).is_some_and(is_dxf_file) {
        let lost = host_dxf_lost(s, version);
        report_lost(s, &mut r, "drawing.dxf", version, &lost);
    }
    if r.get("path").and_then(Value::as_str).is_some_and(is_drawing_file) {
        report_fonts(s, &mut r);
    }
    Ok(r)
}

/// Name the text styles whose font in the saved file AutoCAD on Windows doesn't have: in the
/// result, and at the command line when the list changed since the last save. Styles from an xref
/// (`XREF|name`) aren't saved: AutoCAD takes them from the xref.
fn report_fonts(s: &mut Session, r: &mut Value) {
    use cadcraft_fonts::windows::{missing_on_windows, windows_font, written_font};
    let portable = r.get("portableFonts").and_then(Value::as_bool).unwrap_or(false);
    let Some(d) = s.try_state().map(|st| st.drawing()) else { return };
    let fonts: Vec<(String, String)> = d
        .text_styles
        .iter()
        .filter(|t| !t.name.contains('|') && missing_on_windows(written_font(&t.font, portable)))
        .map(|t| (t.name.clone(), t.font.clone()))
        .collect();
    let list = fonts.iter().map(|(style, font)| format!("{style} ({font})")).collect::<Vec<_>>().join(", ");
    let changed = s.try_state_mut().map(|st| std::mem::replace(&mut st.fonts_noted, list.clone()) != list).unwrap_or(true);
    if fonts.is_empty() {
        return;
    }
    if changed {
        let hint = if fonts.iter().any(|(_, font)| windows_font(font).is_some()) {
            " SAVEAS with portableFonts writes Windows fonts for those that have one."
        } else {
            ""
        };
        s.echo(format!("Fonts AutoCAD on Windows doesn't have: {list}.{hint}"));
    }
    if let Some(o) = r.as_object_mut() {
        o.insert("nonPortableFonts".into(), json!(fonts.iter().map(|(style, font)| json!({ "style": style, "font": font })).collect::<Vec<_>>()));
    }
}

fn run_qsave_reporting(s: &mut Session, p: &Value) -> Result<Value> {
    save_reporting(s, p, run_save, None)
}

fn run_saveas_reporting(s: &mut Session, p: &Value) -> Result<Value> {
    let asked = save_options("saveas", p)?.version;
    save_reporting(s, p, run_saveas, asked)
}

/// Encode bytes with the standard padded Base64 alphabet.
pub fn base64_encode(data: &[u8]) -> String {
    craft_mime::base64::STANDARD.encode(data)
}

/// Decode the legacy file/control Base64 form, retaining its permissive alphabet and padding.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    craft_mime::base64_compat::decode(s).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;
    use crate::temp_dir::TempDir;

    #[test]
    fn save_copy_hook_sees_the_saved_view_and_leaves_the_open_drawing_alone() {
        fn record_view(d: &mut super::Drawing) {
            d.new_handle();
            if let Some((_, height)) = d.header.saved_view() {
                d.header.set_f64("USERR1", height);
            }
        }

        let mut s = Session::new();
        let view = crate::View { height: 42.0, ..Default::default() };
        assert!(s.state_mut().unwrap().set_view(view));
        let st = s.state().unwrap();
        let before = (st.drawing().header.saved_view(), st.is_dirty(), st.undo.len());
        let next = st.drawing().next_handle();
        let copy = super::drawing_to_save_with(&s, Some(record_view)).unwrap();

        assert_eq!(copy.header.f64("USERR1", 0.0), view.height);
        assert_ne!(st.drawing().header.f64("USERR1", 0.0), view.height);
        assert_eq!((st.drawing().header.saved_view(), st.is_dirty(), st.undo.len()), before);
        assert_eq!(st.drawing().next_handle(), next);
        assert_ne!(copy.next_handle(), next);
    }

    #[test]
    fn save_copy_preserves_sharing_without_a_hook_or_a_new_view() {
        let s = Session::new();
        let saved = super::drawing_to_save_with(&s, None).unwrap();
        assert!(std::sync::Arc::ptr_eq(&saved, s.state().unwrap().drawing()));
    }

    #[test]
    #[cfg(panic = "unwind")]
    fn save_copy_recovers_the_view_without_retrying_a_panicking_hook() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static CALLS: AtomicUsize = AtomicUsize::new(0);
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        struct HostError;
        impl Drop for HostError {
            fn drop(&mut self) {
                DROPS.fetch_add(1, Ordering::Relaxed);
                panic!("host cleanup failed");
            }
        }

        fn broken(d: &mut super::Drawing) {
            d.new_handle();
            CALLS.fetch_add(1, Ordering::Relaxed);
            d.header.set_saved_view(cadcraft_geom::Vec2::new(1.0, 2.0), 2.0);
            d.header.set_str("LASTSAVEDBY", "incomplete");
            std::panic::panic_any(HostError);
        }

        let mut s = Session::new();
        let view = crate::View { height: 72.0, ..Default::default() };
        assert!(s.state_mut().unwrap().set_view(view));
        let next = s.state().unwrap().drawing().next_handle();
        let saved = super::drawing_to_save_with(&s, Some(broken)).unwrap();

        assert_eq!(CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(DROPS.load(Ordering::Relaxed), 1);
        assert_eq!(saved.header.saved_view(), Some((view.center, view.height)));
        assert_ne!(saved.header.str("LASTSAVEDBY", ""), "incomplete");
        assert_eq!(s.state().unwrap().drawing().next_handle(), next);
        assert_eq!(saved.next_handle(), next);
    }

    #[test]
    fn zoom_on_open_fits_the_model_again_at_the_real_canvas_size_and_leaves_the_file_clean() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Line, Space};
        use cadcraft_geom::{Vec2, Vec3};

        let mut d = Drawing::new_metric();
        let line = Line { a: Vec3::new(1e6, 20.0, 0.0), b: Vec3::new(1e6 + 900.0, 80.0, 0.0) };
        d.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap();
        d.header.set_saved_view(Vec2::new(0.0, 0.0), 10.0);
        let mut s = Session::new();
        s.viewport_px = (1200.0, 400.0);
        s.execute("options", &json!({"ZOOMONOPEN": 1})).unwrap();
        let i = s.open_drawing(d.clone(), "far.dxf", None);
        let reply = super::opened(&s, i, true);
        assert_eq!(reply["saved_view"], false, "let the window fit the first frame");
        let before = s.docs[i].view();
        assert!(before.center.x > 1e6 && before.height * 3.0 >= 900.0, "{before:?}");

        s.viewport_px = (400.0, 1200.0);
        s.fit_on_first_frame().unwrap();
        let fitted = s.docs[i].view();
        assert!(fitted.height > before.height && fitted.height / 3.0 >= 900.0, "{fitted:?}");
        assert!(!s.docs[i].is_dirty());
        assert_eq!(s.docs[i].doc.header.saved_view(), d.header.saved_view());

        s.execute("options", &json!({"ZOOMONOPEN": 0})).unwrap();
        let j = s.open_drawing(d, "far.dxf", None);
        assert_eq!(super::opened(&s, j, true)["saved_view"], true);
        assert!(s.docs[j].view().center.x < 1e6);
        assert_eq!(s.docs[i].view(), fitted, "the preference affects only later opens");
    }

    #[test]
    fn zoom_on_open_keeps_a_blank_models_saved_view() {
        let mut d = cadcraft_doc::Drawing::new_metric();
        let center = cadcraft_geom::Vec2::new(700.0, 900.0);
        d.header.set_saved_view(center, 20.0);
        let mut s = Session::new();
        s.execute("options", &json!({"ZOOMONOPEN": 1})).unwrap();
        let i = s.open_drawing(d, "blank.dxf", None);
        assert_eq!(s.docs[i].view().center, center);
        assert_eq!(super::opened(&s, i, true)["saved_view"], true);
    }

    #[test]
    fn zoom_on_open_fits_the_model_behind_a_saved_layout_without_moving_the_sheet() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, Space, Viewport};
        use cadcraft_geom::{Vec2, Vec3};

        let mut d = Drawing::new_metric();
        d.layouts = vec![Layout::new("A", 1)].into();
        d.header.set_i64("TILEMODE", 0);
        d.header.set_saved_view(Vec2::new(0.0, 0.0), 10.0);
        let vp = Viewport { width: 90.0, height: 60.0, id: 1, ..Viewport::default() };
        d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
        let line = Line { a: Vec3::new(1e6, 20.0, 0.0), b: Vec3::new(1e6 + 900.0, 80.0, 0.0) };
        d.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap();

        let mut s = Session::new();
        let original = s.open_drawing(d.clone(), "original.dwg", None);
        s.execute("options", &json!({"ZOOMONOPEN": 1})).unwrap();
        let fit = s.open_drawing(d, "fit.dwg", None);
        assert_eq!(s.docs[fit].space, Space::Paper("A".into()));
        assert_eq!(s.docs[fit].view(), s.docs[original].view());
        assert_eq!(super::opened(&s, fit, true)["saved_view"], true);
        assert!(s.docs[fit].model_view().center.x > 1e6);
        assert!(!s.docs[fit].is_dirty());
    }

    /// A drawing opened on a layout tab reports a saved view only when it was read from the file
    /// (the layout's sheet viewport): a fit made at open time used the session's stale canvas
    /// size, so a viewer still fits it on its first frame.
    #[test]
    fn the_open_reply_reports_only_a_read_sheet_view_as_saved() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Space, Viewport};
        for sheet in [true, false] {
            let mut d = Drawing::new_metric();
            d.layouts = vec![Layout::new("A", 1)].into();
            d.header.set_i64("TILEMODE", 0);
            if sheet {
                let vp = Viewport { width: 90.0, height: 60.0, id: 1, ..Viewport::default() };
                d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
            }
            let mut s = Session::new();
            let i = s.open_drawing(d, "t", None);
            assert_eq!(s.docs[i].space, Space::Paper("A".into()));
            assert_eq!(super::opened(&s, i, true)["saved_view"], json!(sheet), "sheet viewport: {sheet}");
        }
    }

    /// A layout with no sheet view fits its visible content on its first frame, so a Model fit
    /// that OPEN refused (no view holds the drawing) is not reported as one a viewer keeps.
    #[test]
    fn the_open_reply_does_not_refuse_a_layout_with_no_sheet_view_for_the_model_fit() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, Space};
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_metric();
        d.layouts = vec![Layout::new("A", 1)].into();
        d.header.set_i64("TILEMODE", 0);
        // A span no view holds: the Model fit is refused at open.
        let span = EntityKind::Line(Line { a: Vec3::new(-1e308, 0.0, 0.0), b: Vec3::new(1e308, 0.0, 0.0) });
        d.add(&Space::Model, Common::default(), span).unwrap();
        let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
        d.add(&Space::Paper("A".into()), Common::default(), line).unwrap();
        let mut s = Session::new();
        let i = s.open_drawing(d, "t", None);
        assert_eq!(s.docs[i].space, Space::Paper("A".into()));
        let r = super::opened(&s, i, true);
        assert_eq!(r["view_refused"], json!(false), "{r}");
        assert_eq!(r["saved_view"], json!(false), "{r}");
    }

    /// The first frame of a layout with no sheet view fits what is visible on it, as its first
    /// switch does: geometry on a turned-off layer, which ZOOM Extents counts, does not make the
    /// view taller.
    #[test]
    fn the_first_frame_of_a_layout_with_no_sheet_view_fits_its_visible_content() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, Space};
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_metric();
        d.layouts = vec![Layout::new("A", 1)].into();
        d.header.set_i64("TILEMODE", 0);
        d.ensure_layer("Off");
        d.layer_mut("Off").unwrap().on = false;
        let far = EntityKind::Line(Line { a: Vec3::new(1e6, 1e6, 0.0), b: Vec3::new(1e6, 1e6 + 1.0, 0.0) });
        d.add(&Space::Paper("A".into()), Common { layer: "Off".into(), ..Common::default() }, far).unwrap();
        let near = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
        d.add(&Space::Paper("A".into()), Common::default(), near).unwrap();
        let mut s = Session::new();
        s.open_drawing(d, "t", None);
        s.viewport_px = (1200.0, 800.0);
        s.fit_on_first_frame().unwrap();
        let v = s.state().unwrap().view();
        assert!(v.height < 1e3, "the visible line is fitted, not the turned-off one: {v:?}");
        assert!((v.center.x - 50.0).abs() < v.height && (v.center.y - 25.0).abs() < v.height, "{v:?}");
    }

    /// A visible line taller than a number can hold is no fit of its own: the first frame falls
    /// back to ZOOM Extents, which holds it, instead of keeping the default view.
    #[test]
    fn the_first_frame_of_a_layout_holds_a_visible_line_no_fit_of_its_own_can_hold() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, Space};
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_metric();
        d.layouts = vec![Layout::new("A", 1)].into();
        d.header.set_i64("TILEMODE", 0);
        let tall = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(0.0, 1.6e308, 0.0) });
        d.add(&Space::Paper("A".into()), Common::default(), tall).unwrap();
        let mut s = Session::new();
        s.open_drawing(d, "t", None);
        s.viewport_px = (1200.0, 800.0);
        s.fit_on_first_frame().unwrap();
        let v = s.state().unwrap().view();
        assert!(v.height >= 1.6e308, "the line is in the view, not the default one: {v:?}");
    }

    /// Notes join the warnings a result already has instead of replacing them, and are said on
    /// the command line.
    #[test]
    fn notes_are_added_to_the_warnings_a_result_has() {
        let mut s = Session::new();
        let mut r = json!({ "warnings": ["kept"] });
        super::report_notes(&mut s, &mut r, vec!["added".into()]);
        assert_eq!(r["warnings"], json!(["kept", "added"]));
        let mut r = json!({});
        super::report_notes(&mut s, &mut r, Vec::new());
        assert!(r.get("warnings").is_none());
        super::report_notes(&mut s, &mut r, vec!["first".into()]);
        assert_eq!(r["warnings"], json!(["first"]));
        assert!(s.log.ends_with(&["added".to_string(), "first".to_string()]), "{:?}", s.log);
    }

    /// Whether the `.bak` name is taken is asked without following a link there: a dangling link
    /// counts as taken, so a file that doesn't look like a drawing leaves it alone.
    #[cfg(unix)]
    #[test]
    fn a_link_at_the_bak_name_counts_as_a_backup_without_being_followed() {
        let dir = TempDir::new("cc-bak-link");
        let path = dir.join("plain.dxf");
        std::fs::write(&path, "just some text, not a drawing").unwrap();
        let bak = super::backup_path(&path);
        std::os::unix::fs::symlink(dir.join("nowhere"), &bak).unwrap();
        super::backup(&path).unwrap();
        assert!(std::fs::symlink_metadata(&bak).unwrap().file_type().is_symlink(), "the link is left as it was");
    }

    /// A backup is never more open than the drawing or the old `.bak`, and loses the group bits when
    /// it would keep the old `.bak`'s group while the drawing is in another.
    #[cfg(unix)]
    #[test]
    fn backup_mode_drops_group_bits_for_a_different_group() {
        use super::backup_mode;
        assert_eq!(backup_mode(0o640, 10, None), 0o640);
        assert_eq!(backup_mode(0o640, 10, Some((0o664, 10))), 0o640);
        assert_eq!(backup_mode(0o640, 10, Some((0o664, 20))), 0o600);
        assert_eq!(backup_mode(0o644, 10, Some((0o644, 20))), 0o604);
        assert_eq!(backup_mode(0o600, 10, Some((0o664, 10))), 0o600);
    }

    /// With no `.bak` yet, the first backup takes the drawing's group (when the user is in another
    /// group, as `id -G` says), never the group the new file would be created in.
    #[cfg(unix)]
    #[test]
    fn first_backup_takes_the_drawings_group() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
        let dir = TempDir::new("first-bak-grp");
        let src = dir.join("a.dxf");
        std::fs::write(&src, "0\nSECTION\n2\nHEADER\n0\nENDSEC\n0\nEOF\n").unwrap();
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o640)).unwrap();
        let own = std::fs::metadata(&src).unwrap().gid();
        let other = std::process::Command::new("id")
            .arg("-G")
            .output()
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().filter_map(|g| g.parse::<u32>().ok()).find(|g| *g != own));
        if let Some(gid) = other {
            chown(&src, None, Some(gid)).unwrap();
        }
        super::backup(&src).unwrap();
        let (s, b) = (std::fs::metadata(&src).unwrap(), std::fs::metadata(super::backup_path(&src)).unwrap());
        assert_eq!((b.gid(), b.mode() & 0o777), (s.gid(), 0o640));
    }

    /// The fail-safe when the group cannot be adopted: no group bits, `other` capped by the group's.
    #[cfg(unix)]
    #[test]
    fn without_group_drops_group_bits_and_caps_other() {
        assert_eq!(super::without_group(0o640, 0o640), 0o600);
        assert_eq!(super::without_group(0o604, 0o604), 0o600);
        assert_eq!(super::without_group(0o644, 0o644), 0o604);
    }

    fn active_title(s: &Session) -> String {
        s.state().unwrap().title.clone()
    }

    #[test]
    fn script_command_runs_a_scr_file() {
        let dir = TempDir::new("script");
        let path = dir.file("run.scr", "; a comment\ncircle 50,25 20\nrectang 0,0 100,60\n");
        let mut s = Session::new();
        let r = s.execute("script", &json!({ "path": path })).unwrap();
        assert_eq!(r["lines"], 3);
        assert_eq!(s.state().unwrap().doc.model.len(), 2, "the comment is skipped, circle and rectang draw");
    }

    #[test]
    fn script_command_runs_inline_text() {
        let mut s = Session::new();
        let r = s.execute("script", &json!({ "text": "circle 50,25 20\nrectang 0,0 100,60\n" })).unwrap();
        assert_eq!(r["lines"], 2);
        assert_eq!(s.state().unwrap().doc.model.len(), 2, "both lines draw");
    }

    #[test]
    fn script_command_reports_a_missing_file() {
        let mut s = Session::new();
        let e = s.execute("script", &json!({ "path": "no/such/script.scr" })).unwrap_err().to_string();
        assert!(e.contains("no/such/script.scr"), "{e}");
        assert_eq!(s.state().unwrap().doc.model.len(), 0);
    }

    /// A script that runs itself must be refused, not recurse until the stack dies.
    #[test]
    fn a_script_cannot_start_a_script() {
        let dir = TempDir::new("script");
        let inner = dir.file("inner.scr", "circle 0,0 1\n");
        let outer = dir.file("outer.scr", format!("script {}\ncircle 0,0 2\n", json!({ "path": inner })));
        let mut s = Session::new();
        let e = s.execute("script", &json!({ "path": outer })).unwrap_err().to_string();
        assert!(e.contains("already running"), "{e}");
    }

    #[test]
    fn typed_script_prompts_for_the_file_then_runs_or_reports_it() {
        let dir = TempDir::new("script");
        let good = dir.file("typed.scr", "circle 0,0 1\n");
        let mut s = Session::new();
        s.cmdline("script").unwrap();
        assert!(s.running.is_some(), "SCRIPT asks for the file name");
        s.cmdline(&good).unwrap();
        assert!(s.running.is_none());
        assert_eq!(s.state().unwrap().doc.model.len(), 1);

        // A file that cannot be read: the error is echoed, the command still ends.
        s.cmdline("script").unwrap();
        s.cmdline("no/such/script.scr").unwrap();
        assert!(s.running.is_none());
        assert!(s.log.iter().any(|l| l.contains("no/such/script.scr")), "{:?}", s.log);
    }

    #[test]
    fn closing_earlier_inactive_drawing_keeps_active_drawing() {
        let mut s = Session::new();
        s.execute("new", &json!({})).unwrap();
        s.execute("new", &json!({})).unwrap();
        s.execute("document.switch", &json!({"index": 1})).unwrap();
        assert_eq!(active_title(&s), "Drawing2");
        s.execute("close", &json!({"index": 0})).unwrap();
        assert_eq!(active_title(&s), "Drawing2");
        assert_eq!(s.docs.len(), 2);
    }

    #[test]
    fn closing_later_inactive_drawing_keeps_active_drawing() {
        let mut s = Session::new();
        s.execute("new", &json!({})).unwrap();
        s.execute("new", &json!({})).unwrap();
        s.execute("document.switch", &json!({"index": 1})).unwrap();
        s.execute("close", &json!({"index": 2})).unwrap();
        assert_eq!(active_title(&s), "Drawing2");
    }

    #[test]
    fn next_and_previous_drawing_wrap_round_and_end_the_running_command() {
        let mut s = Session::new();
        s.execute("new", &json!({})).unwrap();
        s.execute("new", &json!({})).unwrap();
        assert_eq!((s.docs.len(), s.active), (3, 2));
        assert_eq!(s.execute("document.next", &json!({})).unwrap()["index"], 0, "after the last comes the first");
        assert_eq!(s.active, 0);
        assert_eq!(s.execute("document.prev", &json!({})).unwrap()["index"], 2, "before the first comes the last");
        s.execute("document.prev", &json!({})).unwrap();
        assert_eq!(s.active, 1);
        s.cmdline("line").unwrap();
        assert!(s.running.is_some());
        s.execute("document.next", &json!({})).unwrap();
        assert!(s.running.is_none(), "a command left running belongs to the drawing it started in");
        assert_eq!(s.active, 2);
    }

    #[test]
    fn next_drawing_with_one_drawing_open_changes_nothing() {
        let mut s = Session::new();
        assert_eq!(s.docs.len(), 1);
        assert_eq!(s.execute("document.next", &json!({})).unwrap()["index"], 0);
        assert_eq!(s.execute("document.prev", &json!({})).unwrap()["index"], 0);
        assert_eq!(s.docs.len(), 1);
    }
}

#[cfg(test)]
mod pr193_tests {
    use super::*;
    use crate::Session;

    #[test]
    fn failed_store_keeps_unsaved_changes_and_delivered_save_clears_them() {
        let mut s = Session::new();
        s.cmdline("circle 4,4 1").unwrap();
        let st = s.state().unwrap();
        let title = st.title.clone();
        assert!(st.is_dirty() && st.path.is_none());

        // The file route is unavailable or fails (the web without a download): no success, still dirty.
        let failed = commit_save(&mut s, "a/Owned.dxf", b"0\nEOF\n", |_, _| Err(bad("save", "no download")));
        assert!(failed.is_err());
        let st = s.state().unwrap();
        assert!(st.is_dirty(), "a save that delivered nothing must keep the unsaved state");
        assert_eq!((st.path.as_deref(), st.title.as_str()), (None, title.as_str()));

        // The file route took the bytes (written, or a download started): saved under that name.
        let mut got = None;
        let n = commit_save(&mut s, "a/Owned.dxf", b"0\nEOF\n", |p, b| {
            got = Some((p.to_string(), b.len()));
            Ok(())
        })
        .unwrap();
        assert_eq!((n, got), (6, Some(("a/Owned.dxf".to_string(), 6))));
        let st = s.state().unwrap();
        assert!(!st.is_dirty());
        assert_eq!((st.path.as_deref(), st.title.as_str()), (Some("a/Owned.dxf"), "Owned.dxf"));
        assert_eq!(saved("a/Owned.dxf", n)["bytes"], 6);
    }

    /// A host that stores the files keeps the drawing's own file on Save only (#4283).
    #[test]
    fn only_a_save_to_the_drawings_own_file_is_delivered_as_a_save() {
        let own = Some("Plan.dxf");
        assert_eq!(Delivery::of_save("save", own, "Plan.dxf"), Delivery::Save);
        assert_eq!(Delivery::of_save("saveas", own, "Plan.dxf"), Delivery::SaveAs, "Save As under the suggested name");
        assert_eq!(Delivery::of_save("save", own, "Other.dxf"), Delivery::SaveAs);
        assert_eq!(Delivery::of_save("save", None, "Drawing1.dxf"), Delivery::SaveAs, "the first save");
        assert_eq!(Delivery::of_save("saveas", own, "Plan.png"), Delivery::Export, "an image is not the drawing");
    }
}

#[cfg(test)]
mod proxy_objects_import_on_open_tests {
    use super::*;
    use cadcraft_doc::{Common, Entity, EntityKind, Handle, Line, Space, Unknown};
    use cadcraft_geom::Vec3;

    /// A drawing with one proxy whose picture is a line.
    fn with_proxy() -> Drawing {
        let mut d = Drawing::new_metric();
        let drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
        let unknown = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![drawn] };
        d.add(&Space::Model, Common::default(), EntityKind::Unknown(unknown)).unwrap();
        d
    }

    fn proxies(s: &Session, i: usize) -> usize {
        s.docs[i].doc.model.iter().filter(|e| matches!(&e.kind, EntityKind::Unknown(u) if !u.graphics.is_empty())).count()
    }

    #[test]
    fn a_proxy_opens_as_it_is_unless_proxyobjectsimport_says_otherwise() {
        let mut s = Session::new();
        let i = add_read(&mut s, with_proxy(), false, "a.dxf", None, None);
        assert_eq!(proxies(&s, i), 1, "left as read by default");
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(1)).unwrap();
        let i = add_read(&mut s, with_proxy(), false, "b.dxf", None, None);
        assert_eq!(proxies(&s, i), 0, "exploded as it opens");
        assert!(s.docs[i].doc.model.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == 5.0)), "into its picture");
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(2)).unwrap();
        let i = add_read(&mut s, with_proxy(), false, "c.dxf", None, None);
        assert_eq!(proxies(&s, i), 0);
        assert!(s.docs[i].doc.model.iter().any(|e| matches!(&e.kind, EntityKind::Insert(n) if n.block.starts_with("PROXY_"))), "into a block");
    }

    #[test]
    fn exploding_the_block_a_proxy_became_keeps_the_proxys_linetype_and_lineweight() {
        use cadcraft_doc::Lineweight;
        let mut d = Drawing::new_metric();
        let mut drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
        drawn.common.linetype = "ByBlock".into();
        drawn.common.lineweight = Lineweight::ByBlock;
        let unknown = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![drawn] };
        let common = Common { linetype: "DASHED".into(), lineweight: Lineweight::Mm100(50), ..Common::default() };
        d.add(&Space::Model, common, EntityKind::Unknown(unknown)).unwrap();
        let mut s = Session::new();
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(2)).unwrap();
        add_read(&mut s, d, false, "a.dxf", None, None);
        let reference =
            s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).map(|e| e.handle).expect("a block reference");
        s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
        let piece = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).cloned().expect("the picture's line");
        assert_eq!(piece.common.linetype, "DASHED", "ByBlock linetype is the reference's");
        assert_eq!(piece.common.lineweight, Lineweight::Mm100(50), "ByBlock lineweight is the reference's");
    }

    #[test]
    fn a_by_layer_reference_passes_on_its_layers_properties_not_the_word() {
        use cadcraft_doc::Lineweight;
        let mut d = Drawing::new_metric();
        d.ensure_layer("A");
        d.ensure_layer("B");
        let a = d.layer_mut("A").unwrap();
        a.linetype = "DASHED".into();
        a.lineweight = Lineweight::Mm100(50);
        a.color = cadcraft_doc::color::Color::Index(1);
        // The picture's line is on another layer than the proxy, with ByBlock everything.
        let mut drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
        drawn.common.layer = "B".into();
        drawn.common.linetype = "ByBlock".into();
        drawn.common.lineweight = Lineweight::ByBlock;
        drawn.common.color = cadcraft_doc::color::Color::ByBlock;
        let unknown = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![drawn] };
        // The proxy itself is ByLayer in everything, on layer A.
        let common = Common { layer: "A".into(), ..Common::default() };
        d.add(&Space::Model, common, EntityKind::Unknown(unknown)).unwrap();
        let mut s = Session::new();
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(2)).unwrap();
        add_read(&mut s, d, false, "a.dxf", None, None);
        let reference =
            s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).map(|e| e.handle).expect("a block reference");
        s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
        let piece = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).cloned().expect("the picture's line");
        assert_eq!(piece.common.linetype, "DASHED", "the linetype layer A gives, not ByLayer on layer B");
        assert_eq!(piece.common.lineweight, Lineweight::Mm100(50));
        assert_eq!(piece.common.color, cadcraft_doc::color::Color::Index(1));
    }

    /// One proxy on layer A, ByLayer in everything, whose picture is a line on `layer` with ByBlock
    /// everything; the line it explodes into.
    fn exploded_by_layer_proxy_piece(layer: &str) -> Entity {
        use cadcraft_doc::Lineweight;
        let mut d = Drawing::new_metric();
        d.ensure_layer("A");
        d.ensure_layer("B");
        let a = d.layer_mut("A").unwrap();
        a.linetype = "DASHED".into();
        a.lineweight = Lineweight::Mm100(50);
        let mut drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
        drawn.common.layer = layer.into();
        drawn.common.linetype = "ByBlock".into();
        drawn.common.lineweight = Lineweight::ByBlock;
        let unknown = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![drawn] };
        d.add(&Space::Model, Common { layer: "A".into(), ..Common::default() }, EntityKind::Unknown(unknown)).unwrap();
        let mut s = Session::new();
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(2)).unwrap();
        add_read(&mut s, d, false, "a.dxf", None, None);
        let reference =
            s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).map(|e| e.handle).expect("a block reference");
        s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
        s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).map(|e| (**e).clone()).expect("the picture's line")
    }

    #[test]
    fn a_layer_0_piece_of_a_by_layer_proxy_stays_by_layer_and_follows_the_proxys_layer() {
        use cadcraft_doc::Lineweight;
        let piece = exploded_by_layer_proxy_piece("0");
        assert_eq!(piece.common.layer, "A", "layer 0 becomes the proxy's layer");
        assert!(piece.common.linetype.eq_ignore_ascii_case("ByLayer"), "still ByLayer, not frozen to what layer A gives now");
        assert_eq!(piece.common.lineweight, Lineweight::ByLayer);
    }

    #[test]
    fn a_piece_on_another_layer_than_a_by_layer_proxy_takes_what_the_proxys_layer_gives() {
        use cadcraft_doc::Lineweight;
        let piece = exploded_by_layer_proxy_piece("B");
        assert_eq!(piece.common.layer, "B");
        assert_eq!(piece.common.linetype, "DASHED");
        assert_eq!(piece.common.lineweight, Lineweight::Mm100(50));
    }

    #[test]
    fn exploding_an_ordinary_block_leaves_its_by_block_linetype_and_lineweight_as_before() {
        use cadcraft_doc::{Block, Insert, Lineweight};
        // A user's block named like a generated one is still an ordinary block.
        for name in ["BOX", "PROXY_BOX"] {
            let mut d = Drawing::new_metric();
            let mut line = Entity::new(Handle(1), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) }));
            line.common.linetype = "ByBlock".into();
            line.common.lineweight = Lineweight::ByBlock;
            let mut block = Block::new(name);
            block.entities.push(line);
            d.blocks.insert(name.into(), std::sync::Arc::new(block));
            let common = Common { linetype: "DASHED".into(), lineweight: Lineweight::Mm100(50), ..Common::default() };
            let reference = d.add(&Space::Model, common, EntityKind::Insert(Insert { block: name.into(), ..Default::default() })).unwrap();
            let mut s = Session::new();
            add_read(&mut s, d, false, "a.dxf", None, None);
            s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
            let piece = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).cloned().expect("the block's line");
            assert!(piece.common.linetype.eq_ignore_ascii_case("ByBlock"), "general EXPLODE is not changed by this PR");
            assert_eq!(piece.common.lineweight, Lineweight::ByBlock);
        }
    }

    #[test]
    fn a_block_with_the_name_and_description_of_a_converted_proxy_is_taken_for_one() {
        use cadcraft_doc::{Block, Insert, Lineweight};
        // The marker is a convention, not provenance: a user block that carries both is treated as
        // a converted proxy, and this pins that.
        let name = "PROXY_BOX";
        let mut d = Drawing::new_metric();
        let mut line = Entity::new(Handle(1), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) }));
        line.common.linetype = "ByBlock".into();
        line.common.lineweight = Lineweight::ByBlock;
        let mut block = Block::new(name);
        block.description = "Picture of a TEST object".into();
        block.entities.push(line);
        d.blocks.insert(name.into(), std::sync::Arc::new(block));
        let common = Common { linetype: "DASHED".into(), lineweight: Lineweight::Mm100(50), ..Common::default() };
        let reference = d.add(&Space::Model, common, EntityKind::Insert(Insert { block: name.into(), ..Default::default() })).unwrap();
        let mut s = Session::new();
        add_read(&mut s, d, false, "a.dxf", None, None);
        s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
        let piece = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).cloned().expect("the block's line");
        assert_eq!(piece.common.linetype, "DASHED");
        assert_eq!(piece.common.lineweight, Lineweight::Mm100(50));
    }
    #[test]
    fn proxies_can_become_blocks_that_explode_back_into_their_picture() {
        use super::super::modify::{ProxyAs, explode_proxies};
        let mut s = Session::new();
        let i = add_read(&mut s, with_proxy(), false, "a.dxf", None, None);
        let proxy = s.docs[i].doc.model.iter().find(|e| matches!(&e.kind, EntityKind::Unknown(_))).map(|e| e.handle).unwrap();
        assert_eq!(explode_proxies(&mut s, ProxyAs::Blocks).unwrap(), 1);
        let d = s.doc().unwrap();
        assert!(d.entity(proxy).is_none());
        let insert = d.model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).expect("a block reference");
        let name = match &insert.kind {
            EntityKind::Insert(i) => i.block.clone(),
            _ => String::new(),
        };
        assert!(name.starts_with("PROXY_") && d.block(&name).is_some_and(|b| b.entities.len() == 1));
        // Its grip sits on the picture, not at the drawing's origin.
        let (at, b) = match &insert.kind {
            EntityKind::Insert(i) => (i.insert, i.insert.xy()),
            _ => (Default::default(), Default::default()),
        };
        let picture = d.model.iter().find(|e| e.handle == insert.handle).map(|e| cadcraft_doc::entity_bounds(d, e, 0)).unwrap_or_default();
        assert!(
            b.x >= picture.min.x - 1e-9 && b.x <= picture.max.x + 1e-9 && b.y >= picture.min.y - 1e-9 && b.y <= picture.max.y + 1e-9,
            "insertion point {at:?} is inside the picture {picture:?}"
        );
        // The reference moves as one object, and EXPLODE takes it apart.
        let h = insert.handle;
        s.execute("move", &json!({"handles": [h.hex()], "delta": [0, 10]})).unwrap();
        s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.model.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == 15.0)), "the picture's line, moved");
    }
    #[test]
    fn a_proxy_block_never_takes_the_name_of_a_block_already_in_the_drawing() {
        use super::super::modify::{ProxyAs, explode_proxies};
        let mut s = Session::new();
        let i = add_read(&mut s, with_proxy(), false, "a.dxf", None, None);
        let proxy = s.docs[i].doc.model.iter().find(|e| matches!(&e.kind, EntityKind::Unknown(_))).map(|e| e.handle).unwrap();
        // A block already has the name the proxy would take, only in other letters.
        let taken = format!("Proxy_{}", proxy.hex());
        s.doc_mut().unwrap().blocks.insert(taken.clone(), std::sync::Arc::new(cadcraft_doc::Block::new(&taken)));
        assert_eq!(explode_proxies(&mut s, ProxyAs::Blocks).unwrap(), 1);
        let d = s.doc().unwrap();
        let used = match &d.model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).expect("a block reference").kind {
            EntityKind::Insert(i) => i.block.clone(),
            _ => String::new(),
        };
        assert!(!used.eq_ignore_ascii_case(&taken), "the proxy's block reused {taken}: {used}");
        assert!(d.block(&taken).is_some_and(|b| b.entities.is_empty()), "the block that was there is untouched");
    }
}
