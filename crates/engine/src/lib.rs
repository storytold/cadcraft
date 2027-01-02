//! The CADCraft engine.
//!
//! Every user-visible action is a command with a stable id (AutoCAD's command names in lower
//! case: `line`, `circle`, `zoom`, `layer`…, plus dotted ids for UI operations). Commands run two
//! ways: programmatically with JSON parameters ([`Session::execute`], no dialogs, used by the
//! control channel, MCP, CLI and scripts) and interactively through prompts ([`Session::start`],
//! [`Session::input`], [`Session::cmdline`]) exactly like typing at AutoCAD's command line.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]
#[cfg(not(target_arch = "wasm32"))]
pub mod agent_settings;
pub mod array_live;

pub mod assoc;
#[cfg(not(target_arch = "wasm32"))]
pub mod atomic_write;
pub mod audit;
pub mod autosave;
pub mod blockedit;
#[cfg(not(target_arch = "wasm32"))]
pub mod capped_read;
pub mod cmd;
pub mod disk_stamp;
pub mod doc_path;
pub mod drawlock;
pub mod file_access;
mod finite;
pub mod grip_dims;
pub mod grips;
mod guard;
pub mod image_lock;
pub mod keyboard;
pub mod launch_defaults;
pub mod lisp;
pub mod mtext_edit;
pub mod pointmod;
pub mod prompt;
pub mod properties;
mod recent;
pub mod render_look;
pub mod sample;
pub mod select;
pub mod settings_dir;
pub mod snap;
pub mod spatial;
pub mod sysvars;
pub mod ucs;
pub mod undoctl;
pub mod units;

use std::sync::Arc;

use cadcraft_doc::{Common, Drawing, Entity, EntityKind, Handle, Space};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use array_live::{ArrayLive, ArrayLiveKind};
pub use cadcraft_doc as doc;
pub use cadcraft_fonts as fonts;
pub use cadcraft_geom as geom;
pub use cadcraft_render as render;
pub use cmd::blocks::WblockPicks;
pub use cmd::blocks::attedit::{AttributeRow, attributes};
pub use cmd::hatch::{HatchPicks, PatternChoice, PickMode, check_hatch_dialog_picks, pattern_choices, pattern_choices_in, register_drawing_patterns};
pub use cmd::{CommandInfo, CommandSpec, command_specs, find_command};
pub use cmd::{ImageAdjust, ImageSettings, LayerWalk, WalkLayer};
pub use prompt::{Accept, AttribAsk, AttribEntry, DisplayOnly, Drag, EditorKind, Input, Interactive, Picker, Prompt, Step, TextEditor};

/// The most selected objects [`Session::selection_anno_others`] shows at their other scales (as
/// grips, a big selection is drawn without them).
pub const MAX_ANNO_OTHERS: usize = 200;
/// The most faded representations [`Session::selection_anno_others`] makes for a whole selection
/// (each selected object can support many scales).
pub const MAX_ANNO_FADED: usize = 1000;

mod doc_state;
mod error;
mod last_used;
mod running;
mod session;
mod settings;
mod view;

pub use doc_state::{DocState, Snapshot};
pub use error::{EngineError, Result};
pub use last_used::{
    LastUsed, LeaderOrder, LeaderType, MLeaderOptions, QLeaderAnnotation, QLeaderAttach, QLeaderReuse, QLeaderReused, QLeaderSettings,
};
pub use running::{PendingWindow, Running};
pub use session::Checkpoint;
pub use settings::Settings;
pub use view::{ModelTile, ModelTiles, View};

/// `<version> (<commit>)`, what `--version` prints after the program name in the app and the CLI.
/// The commit comes from `CADCRAFT_BUILD_SHA` at build time, `dev` without it.
pub fn build_version() -> &'static str {
    static VERSION: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| format!("{} ({})", env!("CARGO_PKG_VERSION"), option_env!("CADCRAFT_BUILD_SHA").unwrap_or("dev")));
    &VERSION
}

/// Apply the user's dimension defaults to the current dimension style of a new drawing (values a
/// style refuses are skipped).
pub fn apply_dim_defaults(defaults: &serde_json::Map<String, serde_json::Value>, d: &mut Drawing) {
    if defaults.is_empty() {
        return;
    }
    let name = d.header.str("DIMSTYLE", "Standard");
    if let Some(style) = d.dim_styles.iter_mut().find(|s| s.name.eq_ignore_ascii_case(&name)) {
        let _ = style.apply_fields(defaults);
        d.sync_dim_vars();
    }
}

impl Session {
    /// Keep `defaults` for new drawings; open drawings keep their styles.
    pub fn set_dim_defaults(&mut self, defaults: serde_json::Map<String, serde_json::Value>) {
        self.dim_defaults = defaults;
    }

    /// The profile's defaults at start-up: kept for new drawings and, when the open drawing is
    /// the untouched first one (no file, nothing drawn or undoable), given to it too, since the
    /// startup drawing is made before the profile is read.
    pub fn restore_dim_defaults(&mut self, defaults: serde_json::Map<String, serde_json::Value>) {
        self.set_dim_defaults(defaults);
        if let [only] = self.docs.as_mut_slice()
            && only.path.is_none()
            && only.undo.is_empty()
            && only.redo.is_empty()
            && only.doc.model.is_empty()
        {
            let mut d = (*only.doc).clone();
            apply_dim_defaults(&self.dim_defaults, &mut d);
            only.doc = std::sync::Arc::new(d);
            only.saved = only.doc.clone();
        }
    }
}

/// Who started the command running now ([`Session::start`]): a person at the command line or
/// from a menu, toolbar or palette, or a program (a script, an AutoLISP `(command …)`, a JSON
/// call). The origin is fixed when the command starts and kept for its whole life: only a
/// person's INSERT opens the Edit Attributes dialog, since nobody is there to answer one that a
/// program opened, and nobody has seen it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    #[default]
    Person,
    Program,
}

/// What the active split viewport's installed display list lets a screen pointer pick.
#[derive(Clone, Debug)]
pub struct ViewPickFilter {
    /// Handles the installed list drew, plus blank MTEXT pick frames inside its built area.
    pub handles: Arc<std::collections::HashSet<Handle>>,
    /// The installed coverage in drawing coordinates: the four corners of a convex quad.
    pub coverage: Option<[Vec2; 4]>,
}

/// The Z of a point being entered, and whether the point names one: typed as a third number, or
/// found on the object snapped to, or kept from the point it is relative to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnteredZ {
    pub z: f64,
    pub given: bool,
}

/// The numeric height and its provenance while a point is being entered or held as LASTPOINT.
#[derive(Clone, Copy, Default)]
pub(crate) struct PointHeight {
    entered: EnteredZ,
    /// A snap supplied only a numeric fallback, which cannot anchor a relative height.
    snap_fallback: bool,
}

impl PointHeight {
    fn supplied(z: f64) -> Self {
        Self { entered: EnteredZ { z, given: true }, snap_fallback: false }
    }
}

/// The editor session: open drawings, settings, the running command and the command log.
pub struct Session {
    pub docs: Vec<DocState>,
    pub active: usize,
    /// Monotonic count of changes to the open drawings and the active one. A screenshot queued
    /// across a switch is rejected even when a later switch returns to the same drawing.
    pub doc_epoch: u64,
    /// How many REFEDIT edits were started in this session ([`cmd::blocks::refedit`]). Kept here,
    /// not in a drawing, so undo can't roll it back and give an edit's number out again.
    pub(crate) refedit_instances: u64,
    pub settings: Settings,
    room_label_defaults: cmd::blocks::roomtag::Defaults,
    pub running: Option<Running>,
    /// How many commands were started, nested transparent ones left out.
    pub commands_started: u64,
    /// How many commands a person started ([`Origin::Person`], transparent ones left out): a
    /// routine that waits for an answer while one starts does not take Repeat back at its end.
    person_starts: u64,
    /// The command the latest of those starts ran: Repeat goes back to it when a routine that
    /// waited meanwhile ends. With its number in `commands_started`.
    person_last: Option<(String, u64)>,
    /// The LISP command `last_command` names and the drawing that defines it: another drawing's
    /// routine of that name is not what Repeat runs ([`Session::repeat_command`]).
    repeat_lisp: Option<(String, u64)>,
    /// How many inputs the session was given ([`Session::input`]): answers to a running command or
    /// to a LISP routine waiting for one, and the Enter that repeats the last command.
    pub inputs: u64,
    /// Who started the command running now ([`Origin`]): a command keeps the origin it started
    /// with, so a scripted or LISP-started INSERT never opens a dialog, even when the user then
    /// answers its prompts by hand.
    command_origin: Origin,
    /// The last command that ended by itself, not cancelled: its number in `commands_started`, and
    /// whether it took new handles (it added to the drawing, and nothing took that back).
    pub last_finished: Option<(u64, bool)>,
    /// XATTACH takes a free name (`plan_1`) for a file whose own is another block's, instead of
    /// refusing it: the file was picked in a dialog, so there is nobody to type another path.
    pub xattach_free_name: bool,
    /// The name of the xref XATTACH or -XREF Attach attached last.
    pub attached_xref: Option<String>,
    /// A script is running ([`Session::script`]); a SCRIPT command inside it is refused.
    in_script: bool,
    /// The LISP evaluator is running ([`Session::lisp_drive`]): what a routine feeds the command
    /// line — the command it starts, or a `'command` token it types into a running one — is the
    /// program's input, so [`Session::start`] records [`Origin::Program`] for it. Saved and
    /// restored around each slice of a routine, so nesting keeps the outer answer.
    program_input: bool,
    /// A LISP routine started the command running now, which may outlive the routine: the points
    /// given to it without a Z stay on the UCS plane ([`Session::point_z`]). A transparent command
    /// run inside it goes by it too.
    lisp_command: bool,
    /// The command suspended while a transparent command (`'ZOOM`, `'PAN`…) prompts inside it;
    /// it resumes when that command ends. One level, as in AutoCAD.
    pub suspended: Option<Running>,
    /// What was pending at the prompt of the suspended command: it comes back with the command.
    suspended_input: session::PendingInput,
    /// The value CAL ended with, as typed text: the answer to the prompt of the command it ran
    /// inside.
    pub(crate) cal_answer: Option<String>,
    /// How many times MSPACE, PSPACE or a layout switch changed the edit space, each of which
    /// drops the live selection window: a window kept for a suspended command is only as good as
    /// the count it was kept at.
    pub(crate) space_switches: u64,
    /// The command history. It is trimmed from the front when it grows long, so to find the lines
    /// echoed since some moment keep a [`Session::log_mark`], not an index into it.
    pub log: Vec<String>,
    /// Lines [`Session::echo`] has added to `log`, trimmed and cleared ones included.
    echoed: u64,
    /// The message of the first input a running command refused ([`Session::take_refusal`]).
    refusal: Option<String>,
    /// How many inputs a running command has refused, whoever gave them ([`Session::refuse`]).
    refusals: u64,
    pub last_command: Option<String>,
    /// The number in `commands_started` of the start that set `last_command`: a command that was refused is counted
    /// there too, but Enter does not repeat it.
    pub last_command_number: u64,
    /// Last TSV payload and optional text height passed to [`Session::start_paste_table`], so
    /// pressing Enter to repeat `pastetable` restarts interactive placement.
    pub(crate) last_paste_table: Option<(String, Option<f64>)>,
    /// The last picture passed to [`Session::start_paste_image`] (PNG file contents), so that Enter repeats `pasteimage`.
    pub(crate) last_paste_image: Option<Vec<u8>>,
    /// LASTPOINT.
    pub last_point: Vec2,
    /// LASTPOINT's Z and whether it was supplied, stored with its XY. Commands that write only
    /// XY clear the stored height even when the coordinates match. See [`Session::last_point3`].
    last_point_z: (Vec2, PointHeight),
    /// The Z of the point being entered: the third number of a typed point
    /// ([`prompt::parse_point3_with`]) or an object snap's, in world coordinates, and whether it
    /// names a height; `None` for a point given without one (typed `x,y`, or picked). See
    /// [`Session::point_z`] and [`Session::point_height`].
    point_z: Option<PointHeight>,
    /// How the point being entered was typed, `(vector, place)`: the numbers typed as a world
    /// vector ([`Session::parse_typed_displacement`]) and the point they name (what LASTPOINT
    /// gets). Set by the command line around the input; `None` for a picked point.
    point_typed: Option<(Vec2, Vec2)>,
    /// `point_typed` on its way from `Session::input` to `feed`, which takes it.
    feed_typed: Option<(Vec2, Vec2)>,
    /// During a command's input handler, the byte length before an opening quote in a decoded name.
    /// `Some(0)` means the entire name was quoted. `None` is ordinary input.
    quoted_name_prefix_len: Option<usize>,
    /// The last point entered in the command the user is in, `(place, vector)`, when it was typed
    /// ([`Session::first_point_as_displacement`]). A transparent command running inside it
    /// leaves it alone.
    last_point_vec: Option<(Vec2, Vec2)>,
    /// AREA and PERIMETER: the last area AREA or MEASUREGEOM measured (in their Add and Subtract
    /// modes the running total) and that area's perimeter. Not saved, as in AutoCAD.
    pub area: f64,
    pub perimeter: f64,
    /// DISTANCE: the last distance DIST or MEASUREGEOM measured (with Multiple points, the total).
    pub distance: f64,
    /// The last segment given at a point prompt (its base point and the point): polar angles
    /// relative to the last segment (POLARMODE bit 1) are measured from it.
    pub last_segment: Option<(Vec2, Vec2)>,
    /// The last typed `@distance<angle` input, as `(distance, angle in radians)`.
    /// Set by [`Session::typed`] and consumed by commands that resolve a deferred
    /// tangent first point (e.g. [`cmd::draw::LineM`]) when the next point is typed
    /// rather than clicked. Cleared at [`Session::start`].
    pub last_polar: Option<(f64, f64)>,
    /// Point modifiers pending at the current point prompt (`FROM`, `M2P`, `.x`, `<a`…).
    pub point_mods: Vec<pointmod::Frame>,
    /// Fallback provenance for the modifier frames that hold heights, in their stack order.
    point_mod_fallbacks: Vec<Option<pointmod::Frame>>,
    /// Cursor position in world coordinates (from the UI; used for direct distance entry).
    pub cursor: Vec2,
    /// The deferred tangent/perpendicular snap under the cursor, if any (from the UI; lets the
    /// rubber band show the line it resolves to).
    pub cursor_deferred: Option<snap::Deferred>,
    /// Whether Ctrl is held right now (from the UI, overwritten every frame). Commands that
    /// change behavior on Ctrl — currently only ARC's "hold Ctrl to switch direction" — read
    /// this instead of receiving modifiers through `Input`, which stays free of UI state.
    pub ctrl_down: bool,
    /// Whether Shift is held right now (from the UI, overwritten every frame). TRIM/EXTEND read
    /// this to temporarily toggle the active mode, as in AutoCAD; commands should gate it through
    /// [`Session::person_input`], which is false for program-fed input.
    pub shift_down: bool,
    /// Origin of the point currently being fed by `input_snapped`; never reused by typed points.
    picked_viewport: Option<snap::ViewportPoint>,
    /// The last drawing comparison (COMPARE), drawn over the drawing it was made for.
    pub compare: Option<cmd::file::compare::Comparison>,
    /// Object snap tracking: acquired points and the path under the cursor (from the UI's
    /// [`Session::snap_cursor`] calls; direct distance entry follows the path).
    pub tracking: snap::tracking::Tracker,
    /// Viewport size in pixels (from the UI; used for zoom and pick apertures).
    pub viewport_px: (f64, f64),
    /// Pixels per drawing unit the canvas is actually showing the current space at, as reported
    /// by the UI when its interaction transform is installed. Picking and pixel-sized tolerances
    /// use it for canvas interaction while the stored view, space and drawing still match the
    /// ones it was reported for, so they follow the geometry on screen while a background
    /// viewport rebuild is pending; navigation and scripted picks use the stored view.
    pub view_scale: Option<f64>,
    /// The drawing, space, active viewport and stored view [`Session::view_scale`] was reported
    /// for; a scripted view change or switch makes picking fall back to the stored view.
    view_scale_view: Option<(u64, Space, Option<Handle>, View)>,
    /// Drawing units per paper unit of the viewport projection the canvas displays, for screen hit
    /// testing while an embedded layout viewport lags a scale change; `None` follows the stored viewport.
    view_anno_view: Option<f64>,
    /// The drawing, space, active viewport and stored view [`Session::view_anno_view`] was reported
    /// for; a view change without a canvas frame makes hit testing fall back to the stored viewport.
    view_anno_view_state: Option<(u64, Space, Option<Handle>, View)>,
    pub clipboard: Vec<Entity>,
    pub clipboard_base: Vec2,
    /// The serial of the copy the UI confirmed for the paste it is about to start (a recovered
    /// paste): the paste cancels instead of starting on another copy that appeared while the
    /// command started (a paused routine's `*error*` handler can copy). Taken by the paste.
    pub paste_expects: Option<u64>,
    pub pending_window: Option<PendingWindow>,
    /// The active split viewport's installed geometry restriction for screen pointer picks;
    /// `None` when no installed viewport constrains picking.
    view_pick_filter: Option<Arc<ViewPickFilter>>,
    /// Whether the input being processed comes from a screen pointer (so the installed pick
    /// handles constrain it); typed or programmatic input leaves it false.
    screen_pointer: bool,
    /// Serial for the next pending selection window's identity.
    window_id: u64,
    /// The document and selection at the press that opened `pending_window` with no command
    /// running and no Shift, until [`Session::idle_release`] takes them.
    idle_press_state: Option<(u64, Vec<Handle>)>,
    /// A selection mode typed at "Select objects" (W, C, F, WP, CP) collecting its points.
    pub select_mode: Option<select::SelectMode>,
    /// SIngle typed at "Select objects": the next selection ends the prompt.
    pub select_single: bool,
    pub untitled_counter: u32,
    /// Dimension style values the user keeps for new drawings (the Options dialog's Dimensions
    /// tab, saved in the profile): DIM* variables or style field names, applied to the current
    /// dimension style of every drawing [`Session::new_drawing`] makes. Empty: the built-in style.
    pub dim_defaults: serde_json::Map<String, serde_json::Value>,
    /// The last dimension created (DIMCONTINUE / DIMBASELINE).
    pub last_dim: Option<Handle>,
    /// Options remembered between invocations of interactive commands.
    pub last_used: LastUsed,
    /// Where `clipboard` came from and the layers, styles and blocks its objects need.
    pub clipboard_source: Option<cmd::clipboard::ClipSource>,
    /// The window last picked with PLOTWINDOW (the Plot dialog's "Window <"): its lower-left and
    /// upper-right corners as the view showed them, in drawing coordinates, and that view's twist
    /// in radians (in a turned view the corners are not the world box's, #3401).
    pub plot_window: Option<([cadcraft_geom::Vec2; 2], f64)>,
    /// The tab (`Model` or a layout's name) both corners of `plot_window` were picked on; empty when
    /// the tab was switched between the two corners, so no tab owns the window.
    pub plot_window_tab: String,
    /// AutoLISP: each drawing's symbols and the routine running ([`lisp`]).
    lisp: lisp::LispState,
    /// How the last LISP run ended (its value or error message).
    lisp_last: Option<std::result::Result<lisp::value::Value, String>>,
    /// What the last HATCHPICK kept (the Hatch and Gradient dialog's picks).
    pub hatch_picks: Option<cmd::hatch::HatchPicks>,
    /// Exact SCALE XY source geometry, consumed by the post-command pass.
    pub(crate) hatch_scale_xy: Option<assoc::HatchScaleXY>,
    /// Groups the group limit kept from being copied with their objects, counted over all the
    /// copies a command makes and reported once: when [`Session::execute`] returns, or after the
    /// input that made the copies.
    pub(crate) groups_left_out: usize,
    /// What the last WBLOCKPICK kept (the Write Block dialog's picks).
    pub wblock_picks: Option<cmd::blocks::WblockPicks>,
    /// The window's menu bar and tool bar as the UI shows them (it reports them every frame).
    pub bars_shown: cmd::interface::InterfaceBars,
    /// The bars MENUBAR, TOOLBAR or RESTOREINTERFACE asked to change, for the UI to apply.
    pub bars_request: cmd::interface::BarsRequest,
    /// The host has no file system (the web): a plotted or exported file a typed call gets back
    /// as base64 is not printed in the command history.
    pub no_file_system: bool,
    /// The object named with a point for the input a prompt picking one object is taking
    /// ([`Session::input_object`]): a pick at exactly that point picks that object
    /// ([`Session::pick_object`]).
    pick_hint: Option<(Handle, Vec2)>,
    /// The press [`Session::click_empty`] or [`Session::input_point_empty`] is delivering: a
    /// point sent to its command or Lisp prompt that cannot pick or snap to anything because the
    /// active viewport has not drawn that area yet, so object picks and snap modifiers report no
    /// hit instead of testing the live model there.
    empty_pick: bool,
    /// The Attribute Definition dialog's answers for the ATTDEF it starts to pick the start point
    /// on screen (everything but the point); the command takes them when it begins.
    pub attdef_answers: Option<Value>,
}

impl Default for Session {
    fn default() -> Self {
        Session::new()
    }
}

impl Session {
    pub fn new() -> Self {
        let mut s = Session::empty();
        s.new_drawing(false);
        s
    }
    /// A session with no open drawing (the Start tab).
    pub fn empty() -> Self {
        // The user's plot style folder, read once per process (STYLESMANAGER reads it again).
        cmd::plotstyle_folder::read_once();
        Session {
            docs: Vec::new(),
            active: 0,
            doc_epoch: 0,
            refedit_instances: 0,
            settings: Settings::default(),
            room_label_defaults: Default::default(),
            running: None,
            commands_started: 0,
            person_starts: 0,
            person_last: None,
            repeat_lisp: None,
            inputs: 0,
            command_origin: Origin::Person,
            last_finished: None,
            xattach_free_name: false,
            attached_xref: None,
            in_script: false,
            program_input: false,
            lisp_command: false,
            suspended: None,
            suspended_input: session::PendingInput::default(),
            cal_answer: None,
            space_switches: 0,
            log: Vec::new(),
            echoed: 0,
            refusal: None,
            refusals: 0,
            last_command: None,
            last_command_number: 0,
            last_paste_table: None,
            last_paste_image: None,
            last_point: Vec2::ZERO,
            last_point_z: (Vec2::ZERO, PointHeight::default()),
            point_z: None,
            point_typed: None,
            feed_typed: None,
            quoted_name_prefix_len: None,
            last_point_vec: None,
            area: 0.0,
            perimeter: 0.0,
            distance: 0.0,
            last_segment: None,
            last_polar: None,
            point_mods: Vec::new(),
            point_mod_fallbacks: Vec::new(),
            cursor: Vec2::ZERO,
            cursor_deferred: None,
            ctrl_down: false,
            shift_down: false,
            picked_viewport: None,
            compare: None,
            tracking: snap::tracking::Tracker::default(),
            viewport_px: (1200.0, 800.0),
            view_scale: None,
            view_scale_view: None,
            view_anno_view: None,
            view_anno_view_state: None,
            clipboard: Vec::new(),
            clipboard_base: Vec2::ZERO,
            paste_expects: None,
            pending_window: None,
            view_pick_filter: None,
            screen_pointer: false,
            window_id: 0,
            idle_press_state: None,
            select_mode: None,
            select_single: false,
            untitled_counter: 0,
            dim_defaults: serde_json::Map::new(),
            last_dim: None,
            last_used: LastUsed::default(),
            clipboard_source: None,
            plot_window: None,
            plot_window_tab: String::new(),
            lisp: lisp::LispState::default(),
            lisp_last: None,
            hatch_picks: None,
            hatch_scale_xy: None,
            groups_left_out: 0,
            wblock_picks: None,
            bars_shown: Default::default(),
            bars_request: Default::default(),
            no_file_system: false,
            pick_hint: None,
            empty_pick: false,
            attdef_answers: None,
        }
    }

    pub fn state(&self) -> Result<&DocState> {
        self.docs.get(self.active).ok_or(EngineError::NoDocument)
    }
    pub fn state_mut(&mut self) -> Result<&mut DocState> {
        self.docs.get_mut(self.active).ok_or(EngineError::NoDocument)
    }
    pub fn try_state(&self) -> Option<&DocState> {
        self.docs.get(self.active)
    }
    pub fn try_state_mut(&mut self) -> Option<&mut DocState> {
        self.docs.get_mut(self.active)
    }
    pub fn try_doc(&self) -> Option<&Drawing> {
        self.try_state().map(|st| &*st.doc)
    }
    pub fn doc(&self) -> Result<&Drawing> {
        Ok(&self.state()?.doc)
    }
    /// Copy-on-write access to the drawing. The revision changes too: a drawing nothing else holds
    /// is edited in place, so a cache keyed by the drawing's pointer alone would miss the edit.
    pub fn doc_mut(&mut self) -> Result<&mut Drawing> {
        let st = self.state_mut()?;
        st.revision += 1;
        Ok(Arc::make_mut(&mut st.doc))
    }
    /// LWDISPLAY, which the drawing keeps in its header; the session's value with none open.
    pub fn lwdisplay(&self) -> bool {
        self.try_doc().map_or(self.settings.lwdisplay, |d| d.header.i64("LWDISPLAY", 0) != 0)
    }
    /// Settings for the active drawing, without caching drawing variables in the profile.
    pub fn drafting_settings(&self) -> Settings {
        let mut settings = self.settings.clone();
        if let Ok(d) = self.doc() {
            settings.snapunit = d.header.snap_unit();
            settings.gridunit = d.header.grid_unit();
            settings.lwdisplay = self.lwdisplay();
        }
        let a = self.input_ucs().rotation();
        settings.ucs_angle = if a.is_finite() { a } else { 0.0 };
        settings
    }
    /// The space commands act on (model space while working inside a layout viewport).
    pub fn space(&self) -> Space {
        self.state().map(DocState::edit_space).unwrap_or_default()
    }
    /// The drawing to pick and select in ([`DocState::pick_doc`]). Screen-pointer input uses the
    /// annotation view of the installed viewport projection while an embedded layout list lags a
    /// scale change; explicit, scripted and programmatic input uses the stored viewport.
    pub fn pick_doc(&self) -> Result<Arc<Drawing>> {
        self.pick_doc_for_screen(false)
    }

    /// The drawing to hit-test in for screen input (or explicit input when `screen` is false and
    /// no screen pointer is being processed): screen input uses the annotation view of the
    /// projection the canvas displays while an embedded viewport awaits its scale rebuild.
    pub(crate) fn pick_doc_for_screen(&self, screen: bool) -> Result<Arc<Drawing>> {
        let st = self.state()?;
        let installed = (screen || self.screen_pointer)
            .then(|| {
                let view = self.view_anno_view?;
                if self.in_script || self.program_input {
                    return None;
                }
                self.view_anno_view_state
                    .as_ref()
                    .filter(|(uid, space, mspace, stored)| st.uid == *uid && st.space == *space && st.mspace == *mspace && st.view() == *stored)?;
                Some(view)
            })
            .flatten();
        Ok(st.pick_doc_at(installed))
    }
    /// The layers frozen in the active MSPACE viewport ([`DocState::viewport_frozen`]): what a
    /// pick or a selection in [`Session::space`] leaves out. Empty with no drawing open.
    pub fn viewport_frozen(&self) -> &[String] {
        self.state().map(DocState::viewport_frozen).unwrap_or_default()
    }
    /// The tab being displayed: Model or a layout, regardless of MSPACE.
    pub fn layout_space(&self) -> Space {
        self.state().map(|s| s.space.clone()).unwrap_or_default()
    }
    /// The selected objects as the view being edited has them ([`DocState::shown_selection`]):
    /// inside an MSPACE viewport, without the objects on layers frozen in that viewport. Commands,
    /// grips and palettes start from this; [`DocState::selection`] holds every selected object.
    pub fn selection(&self) -> Vec<Handle> {
        self.state().map(DocState::shown_selection).unwrap_or_default()
    }
    /// Every selected object ([`DocState::selection`]), also the ones the active MSPACE viewport
    /// does not draw, which [`Session::selection`] leaves out. Adding to the selection or removing
    /// from it starts from this, so that it keeps them.
    pub(crate) fn stored_selection(&self) -> Vec<Handle> {
        self.state().map(|s| s.selection.clone()).unwrap_or_default()
    }
    /// Select `sel` in place of what was selected, and forget the windows that picked that
    /// ([`DocState::selection_windows`]).
    pub fn set_selection(&mut self, sel: Vec<Handle>) {
        if let Ok(st) = self.state_mut() {
            st.forget_windows();
        }
        self.select_keeping_windows(sel);
    }

    /// [`Session::set_selection`] for a pick that adds to the selection or removes from it: the
    /// windows stay for the objects that were and still are selected.
    pub(crate) fn select_keeping_windows(&mut self, sel: Vec<Handle>) {
        if let Ok(st) = self.state_mut() {
            // Switching layouts empties the selection without going through here.
            st.prune_windows();
            let mut seen = std::collections::HashSet::new();
            st.selection = sel.into_iter().filter(|h| seen.insert(*h)).collect();
            st.prune_windows();
        }
    }

    /// The selection windows that picked the current selection's objects (see
    /// [`DocState::selection_windows`]), or `None` when the drawing changed since they were drawn.
    pub fn selection_windows(&self) -> Option<Vec<(select::SelectArea, Vec<Handle>)>> {
        let Ok(st) = self.state() else { return Some(Vec::new()) };
        if st.selection_windows.is_empty() {
            return Some(Vec::new());
        }
        st.windows_apply().then(|| st.selection_windows.clone())
    }

    /// Message on the command line history.
    pub fn echo(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        log::debug!("{m}");
        self.log.push(m);
        self.echoed = self.echoed.saturating_add(1);
        if self.log.len() > 5000 {
            self.log.drain(..1000);
        }
    }

    /// Report an input the running command does not take; the command keeps asking.
    pub(crate) fn refuse(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        self.refusals = self.refusals.wrapping_add(1);
        // What a LISP routine feeds a command itself is not an input of the person or client.
        if !self.program_input {
            self.refusal.get_or_insert_with(|| m.clone());
        }
        self.echo(m);
    }

    /// The message of the first input a running command refused since this was last called. It is
    /// already in the history: such a refusal is no `Err`, because the command keeps asking.
    pub fn take_refusal(&mut self) -> Option<String> {
        self.refusal.take()
    }

    /// A mark in the command history: the number of lines echoed so far. Unlike an index into
    /// `log`, it stays valid when the history is trimmed from the front or cleared.
    pub fn log_mark(&self) -> u64 {
        self.echoed
    }

    /// The lines echoed since `mark` ([`Session::log_mark`]) that the history still holds: all of
    /// them, or the last ones when the history was trimmed past the first.
    pub fn log_since(&self, mark: u64) -> &[String] {
        let new = usize::try_from(self.echoed.saturating_sub(mark)).unwrap_or(usize::MAX);
        self.log.get(self.log.len().saturating_sub(new)..).unwrap_or_default()
    }

    /// Common properties for new objects (CLAYER, CECOLOR, CELTYPE, CELWEIGHT, CELTSCALE).
    pub fn current_common(&self) -> Common {
        let Ok(d) = self.doc() else { return Common::default() };
        let h = &d.header;
        Common {
            layer: h.str("CLAYER", "0"),
            color: cadcraft_color::Color::from_aci(h.i64("CECOLOR", 256) as i16),
            linetype: h.str("CELTYPE", "ByLayer"),
            lineweight: cadcraft_doc::Lineweight::from_dxf(h.i64("CELWEIGHT", -1) as i16),
            ltscale: h.f64("CELTSCALE", 1.0),
            plot_style: h.str("CPLOTSTYLE", "ByLayer"),
            ..Common::default()
        }
    }

    /// Add an entity to the current space with current properties.
    pub fn add_entity(&mut self, kind: EntityKind) -> Result<Handle> {
        self.add_entity_on(kind, None)
    }

    /// Add a new dimension: like [`Session::add_entity`], on the DIMLAYER layer when one is set.
    pub fn add_dimension(&mut self, kind: EntityKind) -> Result<Handle> {
        let layer = Some(self.settings.dimlayer.clone()).filter(|l| !l.is_empty());
        self.add_entity_on(kind, layer.as_deref())
    }

    /// Add an entity to the current space with current properties, except its layer: `layer`
    /// names the one to put it on (made when the drawing has none of that name), `None` is the
    /// current layer.
    pub fn add_entity_on(&mut self, kind: EntityKind, layer: Option<&str>) -> Result<Handle> {
        let mut common = self.current_common();
        // The layer made here, to take it away again if the entity cannot be added.
        let mut made: Option<String> = None;
        if let Some(name) = layer {
            let d = self.doc_mut()?;
            // An existing layer keeps its own spelling: names match without case.
            common.layer = match d.layer(name) {
                Some(existing) => existing.name.clone(),
                None => {
                    d.ensure_layer(name);
                    made = Some(name.to_string());
                    name.to_string()
                }
            };
        }
        let h = self.add_entity_with(kind, common);
        if h.is_err()
            && let Some(name) = made
            && let Ok(d) = self.doc_mut()
        {
            d.layers.retain(|l| l.name != name);
        }
        h
    }

    fn add_entity_with(&mut self, kind: EntityKind, mut common: Common) -> Result<Handle> {
        let space = self.space();
        let true_color = self.doc()?.header.get("CECOLOR_RGB").and_then(|v| v.as_i64());
        if let Some(rgb) = true_color {
            common.color = cadcraft_color::Color::True(cadcraft_color::Rgb::from_u32(rgb as u32));
        }
        // Text, dimensions, multileaders, hatches and block references of annotative styles are
        // annotative, supporting the current annotation scale.
        let d = self.doc()?;
        if d.annotative_by_style(&kind) {
            common.anno_scales = vec![d.current_anno_scale()];
        }
        // Lines, arcs, circles, points, polylines and 2D solids take the current 3D thickness
        // (THICKNESS). RECTANG sets its own, and text never takes it.
        if matches!(
            kind,
            EntityKind::Line(_)
                | EntityKind::Arc(_)
                | EntityKind::Circle(_)
                | EntityKind::Point(_)
                | EntityKind::LwPolyline(_)
                | EntityKind::Solid(_)
        ) {
            common.thickness = Some(d.header.f64("THICKNESS", 0.0)).filter(|t| t.is_finite()).unwrap_or(0.0);
        }
        let h = self.doc_mut()?.add(&space, common, kind)?;
        Ok(h)
    }

    /// The annotation scale of the active MSPACE viewport ([`DocState::anno_view`]).
    pub fn anno_view(&self) -> Option<f64> {
        self.state().ok().and_then(DocState::anno_view)
    }

    /// Record the interaction scale the canvas shows the current stored view at. Picking uses it
    /// for canvas interaction until the stored view, space or active drawing changes without a
    /// canvas frame (a scripted ZOOM, for instance), then falls back to the stored view.
    pub fn set_view_scale(&mut self, scale: f64) {
        if scale.is_finite() && scale > 0.0 {
            self.view_scale = Some(scale);
            self.view_scale_view = self.state().ok().map(|st| (st.uid, st.space.clone(), st.mspace, st.view()));
        } else {
            self.view_scale = None;
            self.view_scale_view = None;
        }
    }

    /// Record the annotation view of the viewport projection the canvas displays for the current
    /// stored view (drawing units per paper unit), or `None` to follow the stored viewport. Screen
    /// hit testing uses it while an embedded layout viewport awaits its scale rebuild; changing the
    /// stored view, space or viewport without a canvas frame falls back to the stored viewport.
    pub fn set_view_anno_view(&mut self, view: Option<f64>) {
        if let Some(view) = view.filter(|v| v.is_finite() && *v > 0.0) {
            self.view_anno_view = Some(view);
            self.view_anno_view_state = self.state().ok().map(|st| (st.uid, st.space.clone(), st.mspace, st.view()));
        } else {
            self.view_anno_view = None;
            self.view_anno_view_state = None;
        }
    }

    /// World units per pixel at the current view, or at the canvas's installed interaction scale
    /// when [`Session::view_scale`] is set for the same stored view. Scripted and program-driven
    /// input uses the stored view, as do view changes made without a canvas frame.
    pub fn pixel_size(&self) -> f64 {
        if !self.in_script
            && !self.program_input
            && let Some(scale) = self.view_scale.filter(|s| s.is_finite() && *s > 0.0)
            && let Some((uid, space, mspace, view)) = self.view_scale_view.as_ref()
            && let Ok(st) = self.state()
            && st.uid == *uid
            && st.space == *space
            && st.mspace == *mspace
            && st.view() == *view
        {
            return 1.0 / scale;
        }
        let v = self.state().map(DocState::view).unwrap_or_default();
        v.height / self.viewport_px.1.max(1.0)
    }

    /// The running interactive command id, or `None` if the command line is idle.
    pub fn active_command_id(&self) -> Option<&str> {
        self.running.as_ref().map(|r| r.id.as_str())
    }

    /// Serializable summary for inspect/automation.
    pub fn summary(&self) -> Value {
        let docs: Vec<Value> = self
            .docs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                serde_json::json!({
                    "index": i, "uid": d.uid, "title": d.title, "path": d.path, "dirty": d.is_dirty(),
                    "entities": d.doc.entity_count(), "active": i == self.active, "revision": d.revision,
                    "blockEditor": d.block_editor(),
                })
            })
            .collect();
        serde_json::json!({
            "documents": docs,
            "prompt": self.prompt_text(),
            "running": self.running.as_ref().map(|r| r.id.clone()),
            "selection": self.selection().iter().map(|h| h.hex()).collect::<Vec<_>>(),
            "settings": self.drafting_settings(),
        })
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../tests/support/temp_dir.rs"]
mod temp_dir;
