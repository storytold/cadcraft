//! The CADCraft egui front end.
//!
//! A thin shell over [`cadcraft_engine::Session`]: panels read engine state and act through
//! commands (`app.run(id, params)`) or the command line (`app.cmdline(text)`). Nothing here owns
//! drawing data. The layout follows the familiar CAD desktop: title and tool bar, file tabs,
//! Tool Sets on the left, the drawing area with its command line, Layers and Properties on the
//! right, layout tabs and drafting toggles in the status bar.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

/// CADCraft as craft-update knows it, with its 128 px icon and accent colour: the update
/// prompt shows both, and an AppImage's menu entry gets the icon.
#[cfg(not(target_arch = "wasm32"))]
pub const UPDATE_APP: craft_update::app::App = craft_update::app::App {
    icon_png: Some(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.cadcraft.png")),
    accent: Some([0x3e, 0xa6, 0xe8]),
    ..craft_update::suite::CADCRAFT
};

#[cfg(not(target_arch = "wasm32"))]
pub mod agents;
pub mod aliasdlg;
pub mod animation;
pub mod attedit;
pub mod attentry;
pub mod autosave;
pub mod bedit;
pub mod canvas;
pub mod capture;
pub mod chrome;
pub mod clipboard;
pub mod closing;
pub mod cmdline;
pub mod context_menu;
pub mod control;
pub mod credits;
pub mod dialogs;
pub mod docking;
mod drawing_fonts;
pub mod fault;
pub mod framework;
// The Find and Replace window behind the FIND command.
pub mod arraydlg;
pub mod finddlg;
pub mod hatchdlg;
mod line_editor;
mod mtext_editor;
mod panel_state;
mod renamedlg;
pub mod spacemouse;
pub mod switch;
// The Edit Text window, opened from the shortcut menu's Edit Text entry.
pub mod textdlg;
// The External References palette.
pub mod xrefs;

pub mod blocks_palette;

pub mod dyngrips;
pub mod dyninput;
pub mod gpu;
pub mod grip_dyn;
pub mod i18n;
pub mod icons;
pub mod keys;
pub mod layers;
pub mod layout_mode;
pub mod managers;
pub mod menus;
pub mod modal;
pub mod opening;
pub mod options;
pub mod os_window;
pub mod palettes;
pub mod parametric;
pub mod plotstyles;
pub mod quick;
pub mod save_changed;
pub mod save_loss;
pub mod shortcut_menus;
pub mod theme;
pub mod title_bar;
#[cfg(not(target_arch = "wasm32"))]
pub mod updates_ui;
pub mod viewcube;
pub mod vpscale;
pub mod wblock;
mod window_edges;

pub mod exchange;
mod file_provider_app;
pub mod file_providers;

use std::path::Path;
use std::sync::mpsc::Receiver;

use cadcraft_doc::{Handle, Space};
use cadcraft_engine::Session;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use control::{ControlRequest, ControlResponse, PendingReply};

/// The host storage key for [`CadApp::prefs_json`].
pub const PREFS_KEY: &str = "cadcraft.prefs";

/// How many recently opened drawings are kept (AutoCAD's default for its file history).
pub const RECENT_FILES: usize = 9;

/// Persisted UI state (serde, so automation can read and set it).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UiState {
    pub docking: docking::Workspace,

    pub interface_language: i18n::Preference,
    pub show_toolsets: bool,
    pub show_palettes: bool,
    pub show_toolbar: bool,
    pub show_file_tabs: bool,
    pub show_status_bar: bool,
    pub show_command_line: bool,
    pub show_viewcube: bool,
    pub show_layer_list: bool,
    /// Keep the system cursor visible over the drawing area (a small crosshair at the centre of the
    /// drawn one) instead of hiding it. Screen magnifiers (Windows Magnifier "follow the mouse
    /// pointer"), screen readers, recorders and remote desktops track the system cursor and lose it
    /// when it is hidden. Off unless the host defaults to it ([`CadApp::set_system_cursor_default`]).
    pub system_cursor: bool,
    /// "Drafting" or "Modeling".
    pub toolset_tab: String,
    pub collapsed_groups: Vec<String>,
    /// Tools the user took out of the Tool Sets palette (command ids); each category's gear
    /// menu puts them back.
    pub hidden_tools: Vec<String>,
    pub properties_all: bool,
    /// Show an in-window menu bar (platforms without a native menu bar, or on request).
    pub in_window_menu: bool,
    pub start_tab: bool,
    pub dialog: Option<String>,
    pub history_lines: usize,
    /// The user's keyboard shortcuts ([`keys`]).
    pub shortcuts: keys::UserKeys,
    /// Interface theme: "system" (follow the OS light/dark appearance), "light" or "dark".
    pub theme: theme::ThemePref,
    /// Animation effects (dialog and menu fades, smoothed scrolling): "system" (follow the OS
    /// setting), "on" or "off".
    pub animations: animation::AnimationPref,
    /// The format Save As suggests: "dxf" or "dwg", for new drawings and opened files alike.
    pub save_format: SaveFormat,
    /// The version ("2000" … "2018") Save As and Export write DXF and DWG files in, for every
    /// drawing, an opened one too. Save (QSAVE) of an opened file keeps that file's version.
    pub save_version: String,
    /// Drawings opened from a path, newest first (File ▸ Open Recent and the Start page).
    pub recent_files: Vec<String>,
    pub(crate) hatch_patterns: std::collections::BTreeMap<String, String>,
    /// The folder the last APPLOAD file came from: the next pick starts there.
    pub last_lisp_dir: Option<String>,
    /// The folder the Command Aliases dialog last imported a `.pgp` file from.
    pub last_pgp_dir: Option<String>,
    /// Options ▸ Display ▸ Use system title bar: where the desktop leaves the window frame to the app (GNOME on
    /// Wayland), keep the desktop's frame instead of the framework's title bar ([`title_bar`]). Kept in the desktop
    /// workspace file, which is read before the window opens.
    pub system_title_bar: bool,
}

/// A DXF/DWG file version (2000 … 2018).
pub use cadcraft_engine::cmd::file::Version as SaveVersion;

/// The default save format, like AutoCAD's Options > Open and Save > "Save as": the format Save As
/// suggests for every drawing, an opened DWG or DXF too. Save (QSAVE) of an opened file keeps its file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveFormat {
    /// CADCraft's native format, and the default.
    #[default]
    Dxf,
    Dwg,
}

impl SaveFormat {
    pub const ALL: [SaveFormat; 2] = [SaveFormat::Dxf, SaveFormat::Dwg];

    /// The file extension, which is also the saved name ("dxf" or "dwg").
    pub fn as_str(self) -> &'static str {
        match self {
            SaveFormat::Dxf => "dxf",
            SaveFormat::Dwg => "dwg",
        }
    }

    pub fn parse(s: &str) -> Option<SaveFormat> {
        SaveFormat::ALL.into_iter().find(|f| f.as_str().eq_ignore_ascii_case(s.trim().trim_start_matches('.')))
    }

    /// The name Save As suggests: this format's extension, replacing a drawing's own (DWG, DXF or
    /// DWT, from a drawing opened from a file); any other extension is kept.
    pub fn suggested_name(self, title: Option<&str>) -> String {
        let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) else { return format!("Drawing.{}", self.as_str()) };
        let path = std::path::Path::new(t);
        match path.extension().and_then(|e| e.to_str()) {
            Some(e) if ["dwg", "dxf", "dwt"].iter().any(|d| d.eq_ignore_ascii_case(e)) => {
                // the extension is ASCII, so this is a char boundary
                let stem = t.get(..t.len().saturating_sub(e.len() + 1)).unwrap_or(t);
                format!("{stem}.{}", self.as_str())
            }
            Some(_) => t.to_owned(),
            None => format!("{t}.{}", self.as_str()),
        }
    }
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            docking: docking::default_workspace(),

            interface_language: i18n::Preference::default(),
            show_toolsets: true,
            show_palettes: true,
            show_toolbar: true,
            show_file_tabs: true,
            show_status_bar: true,
            show_command_line: true,
            show_viewcube: true,
            show_layer_list: false,
            system_cursor: false,
            toolset_tab: "Drafting".into(),
            collapsed_groups: Vec::new(),
            hidden_tools: Vec::new(),
            properties_all: true,
            in_window_menu: !cfg!(target_os = "macos"),
            start_tab: false,
            dialog: None,
            history_lines: 3,
            shortcuts: keys::UserKeys::new(),
            theme: theme::ThemePref::default(),
            animations: animation::AnimationPref::default(),
            save_format: SaveFormat::default(),
            save_version: SaveVersion::default().year().to_string(),
            recent_files: Vec::new(),
            hatch_patterns: Default::default(),
            last_lisp_dir: None,
            last_pgp_dir: None,
            system_title_bar: false,
        }
    }
}

/// Host services (file pickers, clipboard) injected by the app so this crate stays portable.
#[derive(Default)]
pub struct Services {
    pub pick_open: Option<Box<dyn Fn() -> Option<String>>>,
    /// Select a native CADCraft plot-style JSON file.
    pub pick_plot_style_open: Option<Box<dyn Fn() -> Option<String>>>,
    /// Save a native CADCraft plot-style JSON file.
    pub pick_plot_style_save: Option<Box<dyn Fn(&str) -> Option<String>>>,
    pub pick_save: Option<Box<dyn Fn(&str) -> Option<String>>>,
    /// Pick a PDF for PDFIMPORT, listing PDF files first. Where `None`, `pick_open` is used.
    pub pick_pdf: Option<Box<dyn Fn() -> Option<String>>>,
    /// Where set, the file dialogs are shown with this instead of calling `pick_open` /
    /// `pick_save` / `pick_lisp` (which must still be set, to say which dialogs there are), and
    /// the answer is acted on in a later frame ([`CadApp::pick_then`]). macOS needs it: a panel run modally
    /// inside the window's event handler gets the window events of its own resizing sent back
    /// into that handler, and winit aborts the app (#1527).
    pub start_pick: Option<StartPick>,
    /// Pick a `.lsp` file for APPLOAD, starting in the given folder (empty for the default one).
    /// `None` where there is no native file dialog: the desktop without one asks for the name,
    /// and the web (no file system) says to drop the file (`no_file_system`).
    pub pick_lisp: Option<Box<dyn Fn(&str) -> Option<String>>>,
    /// The host has no file system to read a path from (the browser): a dropped file's contents
    /// are what it loads, and APPLOAD says so instead of asking for a name it cannot read.
    pub no_file_system: bool,
    /// Pick a `.pgp` alias file, starting in the folder given (the last import's).
    pub pick_pgp: Option<Box<dyn Fn(Option<&str>) -> Option<String>>>,
    /// Show a folder in the system's file manager, creating it first if needed. `None` where
    /// there is no file manager to open (the web).
    pub open_folder: Option<Box<dyn Fn(&str) -> Result<(), Box<dyn std::error::Error>>>>,
    /// The app binary's last step as the app leaves, run once at the end of its `on_exit`. On
    /// macOS every quit ends the process inside AppKit's terminate, after `on_exit`, so code
    /// after `eframe::run_native` never runs there (the Nightly session record is finished here).
    pub at_exit: Option<AtExitFn>,
}

/// Runs once when the app leaves ([`Services::at_exit`]).
pub type AtExitFn = Box<dyn FnOnce()>;

/// The file dialog to show: Open, PDFIMPORT's PDF picker, Save with the suggested file name,
/// APPLOAD's `.lsp` picker or ALIASEDIT's `.pgp` picker, starting in the given folder (empty
/// for the default one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Open,
    Pdf,
    Save(String),
    PlotStyleOpen,
    PlotStyleSave(String),
    Lisp(String),
    Pgp(String),
}

/// Shows a file dialog without waiting for it and calls the callback (from any thread) with the
/// chosen path, or `None` when the dialog is cancelled ([`Services::start_pick`]).
pub type StartPick = Box<dyn Fn(Pick, Box<dyn FnOnce(Option<String>) + Send>)>;

/// What to do with the path a file dialog chose ([`CadApp::pick_then`]).
type PickDone = Box<dyn FnOnce(&mut CadApp, String) -> Result<Value, String>>;

/// The target of a held command, independent of edits to objects within its workspace.
#[derive(PartialEq, Eq)]
struct DeferredTarget {
    uid: u64,
    // A drawing can become active again before the held request is dispatched.
    active_doc_epoch: u64,
    space: Space,
    viewport: Option<Handle>,
    model_tile: Option<usize>,
    block: Option<String>,
    reference: Option<(Handle, Vec<Handle>)>,
}

impl DeferredTarget {
    fn current(session: &Session) -> Option<Self> {
        let state = session.state().ok()?;
        Some(Self {
            uid: state.uid,
            active_doc_epoch: session.active_doc_epoch(),
            space: state.space.clone(),
            viewport: state.mspace,
            model_tile: (state.space == Space::Model).then_some(state.tiles.active),
            block: state.block_editor().map(str::to_owned),
            reference: state.doc.refedit.as_ref().map(|r| (r.insert, r.path.clone())),
        })
    }
}

/// A control request that changes the drawing, held while a LISP routine owns it. The request
/// stays `QUEUED`, so a transport timeout or a dropped pending reply cancels it before
/// [`ControlRequest::begin`] can let it run. Held requests run in the order they were accepted.
struct DeferredControl {
    command: &'static str,
    request: ControlRequest,
    target: DeferredTarget,
    /// What holding its arguments costs, against the queue's byte bound.
    bytes: usize,
}

/// A file dialog shown with [`Services::start_pick`] that has not answered yet.
struct PendingPick {
    answer: Receiver<Option<String>>,
    /// The drawing (its `uid`) the answer is for: Save As writes that drawing, export and plot
    /// read it, and so on, whichever drawing is active when the answer arrives. `None` for the
    /// dialogs that open a drawing (Open, New from Template, Recover).
    doc: Option<u64>,
    /// The close prompt's Save is waiting for this dialog: its other answers wait too
    /// ([`closing`]).
    for_close: bool,
    then: PickDone,
}

pub struct CadApp {
    pub system_languages: Vec<String>,
    /// Whether the operating system shows animations, as the host reads it; `None` when the OS
    /// states nothing or the host cannot ask ([`animation`]).
    pub system_animations: Option<bool>,
    /// What `ui.system_cursor` goes back to when the interface is reset ([`Self::set_system_cursor_default`]).
    pub system_cursor_default: bool,
    /// Whether the host has a native menu bar: off where the menus stay in the window
    /// ([`Self::set_native_menus`]).
    pub native_menus: bool,
    /// Where an Alt tap stands, with the keys and buttons down: letting go of Alt with nothing else
    /// having happened shows a hidden menu bar ([`menus::alt_shows_menu_bar`]).
    pub(crate) alt_tap: menus::AltTap,
    pub session: Session,
    pub ui: UiState,
    /// The interface's own preferences from the Options dialog ([`options`]).
    pub options: options::UiOptions,
    pub services: Services,
    /// Disabled until an explicit same-origin web host registers a provider.
    pub file_providers: file_providers::Host,
    pub canvas: canvas::CanvasState,
    /// Desktop HID status and navigation preferences; the web host supplies no HID backend.
    pub spacemouse: spacemouse::State,
    /// Calculator data shared by its floating and docked views; durable fields live in prefs.
    pub(crate) quickcalc: palettes::quickcalc::State,
    pub cmd: cmdline::CmdLine,
    pub status: Option<(String, f64)>,
    /// Why the last drawing could not be opened, until [`CadApp::take_open_error`] reads it or a
    /// later drawing opens.
    open_error: Option<String>,
    /// Drawings being read on worker threads ([`opening`]).
    pub opening: opening::Opening,
    pub integrated_titlebar: bool,
    /// Both frames of Use system title bar, where it applies ([`title_bar::TitleBar`]).
    title_bar: Option<title_bar::TitleBar>,
    control_rx: Option<Receiver<ControlRequest>>,
    /// Drawing commands the control channel (desktop `--control` or the web page API) must run
    /// after the LISP routine that owned the drawing ends, in acceptance order
    /// ([`CadApp::drain_deferred`]). Bounded by [`control::MAX_DEFERRED`] and
    /// [`control::MAX_DEFERRED_BYTES`].
    deferred: Vec<DeferredControl>,
    /// Agents in the open window through the ArtCraft Launcher's switch ([`agents`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub agents: agents::Agents,
    /// Fresh surface and identity snapshot (see [`capture`]).
    pub(crate) capture_geometry: Option<capture::CaptureGeometry>,
    /// Monotonic surface epoch, bumped whenever the window/viewport geometry changes.
    pub(crate) capture_epoch: u64,
    /// Monotonic identity epoch, bumped whenever the drawing or focused widget changes (even
    /// when a later change returns to the same value).
    pub(crate) capture_identity_epoch: u64,
    /// Admitted `ui.screenshot` requests, including completed-but-undrained ones.
    pub(crate) shots: capture::Shots,
    pub synthetic: Vec<egui::Event>,
    /// Paste commands waiting for the system clipboard ([`clipboard::defer`]).
    pub(crate) paste: clipboard::Paste,
    /// Keys, text and clipboard events a floating panel's own OS window left over, with the
    /// modifiers held there, for the main window's next input ([`Self::forward_native_input`]).
    forwarded: Vec<egui::Event>,
    forwarded_modifiers: Option<egui::Modifiers>,
    /// Whether something other than the command line owns this frame's Esc ([`cmdline::esc_owned`]),
    /// as things stood before the frame's menus, popups and focused widgets took the key and closed
    /// (#3830). Set at the top of each frame's first pass.
    pub(crate) esc_owned: bool,
    /// Whether a widget other than the drawing had the keyboard as the last pass ended: egui takes
    /// the focus away at the start of the pass an Esc arrives in.
    had_keyboard: bool,
    /// The Copy, Cut and Paste a floating panel's window fired as framework commands, as the clipboard events the
    /// shortcuts read ([`Self::queue_fired_edits`]).
    fired_edits: Vec<egui::Event>,
    /// The main window's own modifiers, put back the frame after forwarded keys went in.
    restore_modifiers: Option<egui::Modifiers>,
    /// The panel arrangement the dock shows and the panels' specs ([`docking::LiveDock`]).
    pub(crate) dock: docking::LiveDock,
    /// Who CADCraft is to the framework's dock and dialogs ([`framework`]).
    framework_host: std::sync::Arc<craft_host::Host>,
    /// The framework dialogs CADCraft keeps open (the update dialogs), run after its own UI.
    pub framework_dialogs: craft_ui::dialog::DialogHost,
    /// One synthetic batch has been put into `RawInput` and is waiting for a real `App::ui` call.
    pub(crate) synthetic_injected: bool,
    /// The agent folders in force while input an agent queued (`ui.click`, `ui.key`, `ui.text`…)
    /// waits for the frames that handle it, or a LISP routine it started runs on in later slices,
    /// so what they do is held to them as the request itself was ([`CadApp::guarded_ui`]).
    pub(crate) agent_input_roots: Option<std::sync::Arc<cadcraft_engine::file_access::AutomationRoots>>,
    /// Counts settled UI passes (one per painted frame; never hidden logic-only ticks or
    /// discarded passes).
    pub ui_frames: u64,
    /// Caps the frame rate when presenting without vsync (see [`gpu::FrameCap`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub frame_cap: Option<gpu::FrameCap>,
    /// Language whose interface fonts are installed (`None` until the first frame).
    fonts_language: Option<&'static str>,
    /// Font-table generation last installed (`None` until the first frame).
    fonts_generation: Option<u64>,
    /// Language last given to egui (and so to the AccessKit root; `None` until the first frame).
    shown_language: Option<&'static str>,
    /// The theme last installed into egui (`None` until the first frame).
    shown_theme: Option<egui::Theme>,
    /// Whether the last applied theme was handed to egui as the System preference.
    shown_follows_system: bool,
    /// Whether egui was last told to animate (`None` until the first frame).
    shown_animations: Option<bool>,
    pub frame_ms: f64,
    pub quit_requested: bool,
    /// The app may close although drawings have unsaved changes (they were dealt with, or the
    /// quit came from the control channel, which never asks).
    pub quit_confirmed: bool,
    /// A close request waiting for "Save changes?" answers ([`closing`]).
    pub closing: Option<closing::Closing>,
    /// A save waiting for an answer about the content the file can't keep ([`save_loss`]).
    pub save_loss: Option<save_loss::Pending>,
    /// The loss the user last agreed to, so saving again doesn't ask again ([`save_loss`]).
    pub save_loss_accepted: Option<save_loss::Accepted>,
    /// A save waiting for an answer about a file another program changed ([`save_changed`]).
    pub save_changed: Option<save_changed::Pending>,
    /// Autosave (desktop; `None` until [`Self::enable_autosave`]).
    pub autosave: Option<cadcraft_engine::autosave::Autosaver>,
    /// Drawing Recovery: autosave files a crashed app left behind.
    pub recovery: autosave::Recovery,
    /// GPU errors and device loss reported by wgpu ([`gpu::GpuFaults`]).
    pub gpu_faults: std::sync::Arc<gpu::GpuFaults>,
    /// The notice shown after one (see [`autosave::gpu_notice`]).
    pub gpu_notice: Option<autosave::GpuNotice>,
    /// Panics caught around the frame ([`fault`]).
    pub fault: fault::UiFault,
    /// The notice shown while autosave fails (see [`autosave::failure_notice`]).
    pub autosave_notice: Option<autosave::AutosaveNotice>,
    /// The Command Aliases dialog while open ([`aliasdlg`]).
    pub alias_dlg: Option<aliasdlg::AliasDlgState>,
    /// The Hatch and Gradient dialog while open or picking ([`hatchdlg`]).
    pub hatch_dlg: Option<hatchdlg::HatchDlgState>,
    rename_dlg: Option<renamedlg::State>,
    /// The Array dialog while open or picking ([`arraydlg`]).
    pub array_dlg: Option<arraydlg::ArrayDlgState>,
    /// The Edit Attributes dialog ([`attedit`]).
    pub attedit: attedit::State,
    /// The Edit Block Definition dialog ([`bedit`]).
    pub bedit: bedit::State,
    /// The Write Block dialog ([`wblock`]).
    pub wblock: wblock::State,
    /// A file dialog shown with [`Services::start_pick`]: its answer, and what to do with it.
    pending_pick: Option<PendingPick>,
    /// The startup update check and its prompt (desktop; [`updates_ui`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub updates_rt: updates_ui::Runtime,
}

/// The numeric keypad's decimal key types a point at the command line, whatever the system's
/// language: with a German (or any decimal-comma) layout it sends a comma, and a comma separates
/// coordinates here (`10,20`), so `2,5` typed on the keypad would be a point instead of a number.
/// The main keyboard's comma stays. Only [`cmdline::keyboard`] passes events through this, and only
/// while the prompt reads numbers or points: text prompts, text fields, dialogs and lists of names
/// keep a keypad comma a comma.
///
/// The keypad key is told apart by its physical key: egui-winit (desktop) maps none for
/// `KeyCode::NumpadDecimal`, and of the other keys that could type a comma only the ISO/JIS extra
/// keys (`IntlBackslash`, `IntlRo`, `IntlYen`) share that. So a comma key press without a physical
/// key, followed by a typed comma, is the keypad's. A release in between doesn't change that; any
/// other event does. The web shell reads the DOM code `NumpadDecimal` as `Period`, the same as the
/// main point key, so there the two can't be told apart and nothing changes.
#[derive(Default)]
pub struct NumpadDecimal {
    armed: bool,
}

impl NumpadDecimal {
    /// Pass the next event through: the keypad's comma becomes a point when `numeric` (the prompt
    /// in force when its text arrives reads numbers or points), and stays a comma otherwise.
    pub fn step(&mut self, e: &mut egui::Event, numeric: bool) {
        match e {
            egui::Event::Key { key: egui::Key::Comma, physical_key: None, pressed: true, .. } => self.armed = true,
            egui::Event::Key { pressed: false, .. } => {}
            egui::Event::Text(t) if self.armed && t == "," => {
                if numeric {
                    *t = ".".into();
                }
                self.armed = false;
            }
            _ => self.armed = false,
        }
    }
}

impl CadApp {
    /// Construct `CadApp` from a session and services with default UI state, options, canvas and command line; no control channel, capture geometry or pending shots are installed.
    pub fn new(mut session: Session, services: Services) -> Self {
        // The window draws frames, and `logic` ticks the session in each: an expression typed at
        // a prompt runs a slice per frame, so Esc reaches it.
        session.lisp_by_frames(true);
        CadApp {
            system_languages: Vec::new(),
            system_animations: None,
            system_cursor_default: false,
            native_menus: cfg!(target_os = "macos"),
            alt_tap: menus::AltTap::default(),
            session,
            ui: UiState::default(),
            options: options::UiOptions::default(),
            services,
            file_providers: file_providers::Host::default(),
            canvas: canvas::CanvasState::default(),
            spacemouse: spacemouse::State::default(),
            quickcalc: palettes::quickcalc::State::default(),
            cmd: cmdline::CmdLine::default(),
            status: None,
            open_error: None,
            opening: opening::Opening::default(),
            integrated_titlebar: false,
            title_bar: None,
            control_rx: None,
            deferred: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            agents: agents::Agents::default(),
            capture_geometry: None,
            capture_epoch: 0,
            capture_identity_epoch: 0,
            shots: capture::Shots::default(),
            synthetic: Vec::new(),
            paste: clipboard::Paste::default(),
            forwarded: Vec::new(),
            forwarded_modifiers: None,
            esc_owned: false,
            had_keyboard: false,
            fired_edits: Vec::new(),
            restore_modifiers: None,
            dock: docking::LiveDock::default(),
            framework_host: framework::host(),
            framework_dialogs: craft_ui::dialog::DialogHost::default(),
            synthetic_injected: false,
            agent_input_roots: None,
            ui_frames: 0,
            #[cfg(not(target_arch = "wasm32"))]
            frame_cap: None,
            fonts_language: None,
            fonts_generation: None,
            shown_language: None,
            shown_theme: None,
            shown_follows_system: false,
            shown_animations: None,
            frame_ms: 0.0,
            quit_requested: false,
            quit_confirmed: false,
            closing: None,
            save_loss: None,
            save_loss_accepted: None,
            save_changed: None,
            autosave: None,
            recovery: autosave::Recovery::default(),
            gpu_faults: std::sync::Arc::default(),
            gpu_notice: None,
            fault: fault::UiFault::default(),
            autosave_notice: None,
            alias_dlg: None,
            hatch_dlg: None,
            rename_dlg: None,
            array_dlg: None,
            attedit: attedit::State::default(),
            bedit: bedit::State::default(),
            wblock: wblock::State::default(),
            #[cfg(not(target_arch = "wasm32"))]
            updates_rt: updates_ui::Runtime::default(),
            pending_pick: None,
        }
    }

    /// Ask for a file with the host's dialog (`pick`) and run `then` with the chosen path, on the
    /// drawing that is active now. `None` when the host has no dialog of that kind. Cancelling
    /// gives `Ok(Null)`. With a synchronous picker the result is `then`'s; with
    /// [`Services::start_pick`] the dialog opens and this returns `Ok(Null)` at once: `then` runs
    /// in a later frame ([`Self::logic`]) with that drawing made active again (if something else
    /// was switched to meanwhile, such as a control-channel `document.switch`), and not at all if
    /// the drawing was closed. Its error, if any, shows in the status bar. With no drawing open
    /// it refuses without showing a dialog. While one dialog is open, no other is shown: the
    /// request is refused with an error, also shown in the status bar.
    pub fn pick_then(
        &mut self,
        pick: Pick,
        then: impl FnOnce(&mut CadApp, String) -> Result<Value, String> + 'static,
    ) -> Option<Result<Value, String>> {
        self.pick_for(pick, true, Box::new(then))
    }

    /// [`Self::pick_then`] for a dialog that opens a drawing (Open, New from Template, Recover):
    /// `then` does not act on the drawing that was active, so it runs whatever was switched to
    /// or closed meanwhile.
    pub fn pick_then_open(
        &mut self,
        pick: Pick,
        then: impl FnOnce(&mut CadApp, String) -> Result<Value, String> + 'static,
    ) -> Option<Result<Value, String>> {
        self.pick_for(pick, false, Box::new(then))
    }

    /// Show the dialog `pick` for `then`, bound to the active drawing when `bound`.
    fn pick_for(&mut self, pick: Pick, bound: bool, then: PickDone) -> Option<Result<Value, String>> {
        let available = match pick {
            Pick::Open => self.services.pick_open.is_some(),
            Pick::PlotStyleOpen => self.services.pick_plot_style_open.is_some(),
            Pick::PlotStyleSave(_) => self.services.pick_plot_style_save.is_some(),
            Pick::Pdf => self.services.pick_pdf.is_some() || self.services.pick_open.is_some(),
            Pick::Save(_) => self.services.pick_save.is_some(),
            Pick::Lisp(_) => self.services.pick_lisp.is_some(),
            Pick::Pgp(_) => self.services.pick_pgp.is_some(),
        };
        if !available {
            return None;
        }
        if self.pending_pick.is_some() {
            return Some(Err(self.refuse_pick("A file dialog is already open; answer it first.".into())));
        }
        // A bound answer must not land on a drawing created or opened while the dialog is up.
        let doc = match (bound, self.session.state()) {
            (false, _) => None,
            (true, Ok(st)) => Some(st.uid),
            (true, Err(e)) => {
                let why = e.to_string();
                return Some(Err(self.refuse_pick(why)));
            }
        };
        if let Some(start) = &self.services.start_pick {
            let (tx, answer) = std::sync::mpsc::channel();
            start(
                pick,
                Box::new(move |path| {
                    let _ = tx.send(path);
                }),
            );
            self.pending_pick = Some(PendingPick { answer, doc, for_close: false, then });
            return Some(Ok(Value::Null));
        }
        let path = match &pick {
            Pick::Open => self.services.pick_open.as_ref().and_then(|f| f()),
            Pick::PlotStyleOpen => self.services.pick_plot_style_open.as_ref().and_then(|f| f()),
            Pick::PlotStyleSave(name) => self.services.pick_plot_style_save.as_ref().and_then(|f| f(name)),
            Pick::Pdf => self.services.pick_pdf.as_ref().or(self.services.pick_open.as_ref()).and_then(|f| f()),
            Pick::Save(name) => self.services.pick_save.as_ref().and_then(|f| f(name)),
            Pick::Lisp(dir) => self.services.pick_lisp.as_ref().and_then(|f| f(dir)),
            Pick::Pgp(dir) => self.services.pick_pgp.as_ref().and_then(|f| f(Some(dir.as_str()).filter(|d| !d.is_empty()))),
        };
        Some(match path {
            Some(path) => then(self, path),
            None => Ok(Value::Null),
        })
    }

    /// A file dialog that is not shown: the reason goes to the status bar too, since a typed or
    /// menu command's result is not shown ([`Self::start`]).
    fn refuse_pick(&mut self, why: String) -> String {
        self.set_status(why.clone());
        why
    }

    /// Start the interactive command `id` with a dialog's answer. `was_prompting`: whether a
    /// command was running when the dialog was asked for. Starting cancels the running command,
    /// so a command started while the dialog was open (a control request, say) is kept and this
    /// one refused instead; one that was already running is cancelled as when the dialog answers
    /// at once.
    pub fn start_after_pick(&mut self, id: &str, was_prompting: bool) -> Result<(), String> {
        if !was_prompting && self.session.prompting() {
            return Err(format!("{}: another command started while the file dialog was open; run it again.", id.to_ascii_uppercase()));
        }
        self.session.start(id).map_err(|e| e.to_string())
    }

    /// Act on the answer of a dialog started with [`Services::start_pick`], once it arrives.
    fn finish_pick(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending_pick else { return };
        match pending.answer.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Ok(None) => self.pending_pick = None,
            // The host dropped the answer without giving one: the dialog never opened (its
            // thread could not start) or failed.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.pending_pick = None;
                self.set_status("The file dialog could not be shown.");
            }
            Ok(Some(path)) => {
                if let Some(PendingPick { doc, then, .. }) = self.pending_pick.take()
                    && let Err(e) = self.make_active(doc, &path).and_then(|()| then(self, path))
                {
                    self.set_status(e);
                }
                ctx.request_repaint();
            }
        }
    }

    /// Make the drawing `uid` active again for the answer `path` of a dialog it asked for, or
    /// refuse when it was closed meanwhile.
    fn make_active(&mut self, uid: Option<u64>, path: &str) -> Result<(), String> {
        let Some(uid) = uid else { return Ok(()) };
        let Some(i) = self.session.docs.iter().position(|d| d.uid == uid) else {
            return Err(format!("The drawing was closed before the file dialog answered; nothing was done with {path}."));
        };
        if self.session.active != i {
            self.run("document.switch", json!({ "index": i }))?;
        }
        Ok(())
    }

    /// The interface language shown: the chosen one, or English when this computer has no font
    /// for it (Chinese or Korean without a suitable font would be boxes).
    pub fn language(&self) -> &'static str {
        let l = self.ui.interface_language.resolve(&self.system_languages);
        if theme::can_show(l) { l } else { "en" }
    }

    /// Draw the canvas on the GPU with the app's wgpu render state (eframe's
    /// `CreationContext::wgpu_render_state`). Without it the canvas draws on the CPU. `stencil`:
    /// the format of the render pass's stencil buffer when the app asked for one (eframe
    /// `NativeOptions::stencil_buffer`); clipped viewports are clipped with it.
    pub fn set_wgpu(&mut self, rs: &egui_wgpu::RenderState, stencil: Option<egui_wgpu::wgpu::TextureFormat>) {
        self.canvas.gpu = Some(gpu::install(rs, &self.gpu_faults, stencil));
        self.canvas.gpu_device = Some(rs.device.clone());
    }

    pub fn with_control(mut self, rx: Receiver<ControlRequest>) -> Self {
        self.control_rx = Some(rx);
        self
    }

    /// Run a command programmatically (or a UI command).
    pub fn run(&mut self, id: &str, params: Value) -> Result<Value, String> {
        if self.file_providers.busy() && matches!(id, "close" | "closeall" | "revert") {
            return Err("finish or cancel the pending file provider operation before closing or reverting".into());
        }
        if let Some(r) = menus::run_ui_command(self, id, &params) {
            return r;
        }
        // The bars as the interface shows them now (a `ui.set` may have just changed one), and any
        // MENUBAR or TOOLBAR request applied at once.
        self.sync_bars();
        let r = self.session.execute(id, &params).map_err(|error| match &error {
            cadcraft_engine::EngineError::BadParams { cmd, msg } if cmd == "hatch.capture" => match msg.as_str() {
                "Pick two opposite corners for the tile" => crate::tl!("Pick two opposite corners for the tile").to_owned(),
                "A segment is too small for the tile capture precision." => {
                    crate::tl!("A segment is too small for the tile capture precision.").to_owned()
                }
                "No complete line segments in the selected tile." => crate::tl!("No complete line segments in the selected tile.").to_owned(),
                _ => error.to_string(),
            },
            _ => error.to_string(),
        });
        self.sync_bars();
        if let Ok(v) = &r
            && let Some(m) = v.get("message").and_then(Value::as_str)
        {
            for l in m.lines() {
                self.session.echo(l.to_string());
            }
        }
        if let Err(e) = &r {
            self.session.echo(e.clone());
        }
        r
    }

    /// Start a command as if typed (interactive when it has prompts).
    pub fn start(&mut self, name: &str) {
        if clipboard::defer(self, name, None) {
            return;
        }
        // Starting another command drops a paste still waiting for the clipboard.
        if !self.paste.running {
            self.paste.cancel();
        }
        if menus::run_ui_command(self, name, &Value::Null).is_some() {
            return;
        }
        self.sync_bars();
        if let Err(e) = self.session.start(name) {
            self.session.echo(e.to_string());
        }
    }

    /// Submit a line of command-line text. A refused line is echoed to the history; the error is
    /// also returned.
    pub fn cmdline(&mut self, text: &str) -> Option<String> {
        self.cmdline_or(text, None)
    }

    /// [`CadApp::cmdline`], but a command name nothing knows (no command, alias, UI command, LISP
    /// command or system variable) runs `fallback` instead: Enter on a partly typed name accepts
    /// the highlighted AutoComplete suggestion.
    pub fn cmdline_or(&mut self, text: &str, fallback: Option<&str>) -> Option<String> {
        self.sync_bars();
        // Repeating the last command (empty line + Enter, or Space, which trims to empty) opens the
        // window of a command that has one (ARRAYRECT, ARRAYPOLAR); every other empty submit keeps
        // the engine's Enter repeat, so the Paste Table payload restore is untouched.
        if text.trim().is_empty()
            && !self.session.prompting()
            && let Some(name) = self.session.last_command.clone()
            && arraydlg::owns_repeat(&name)
        {
            self.start(&name);
            return None;
        }
        if !self.session.prompting() {
            let first = text.split_whitespace().next().unwrap_or("");
            // `cmd {json}` is a programmatic call: the engine runs it with those parameters.
            let json_form = text.trim_start().get(first.len()..).is_some_and(|rest| rest.trim_start().starts_with('{'));
            // A name typed with the Greek keyboard layout active (ΨΛΟΣΕ for CLOSE) is the Latin name's
            // keys, unless it is a command of its own, as it is when the engine starts it: the
            // interface's own commands answer to it too (CLOSE asks about unsaved changes).
            let name = cadcraft_engine::keyboard::latin_keys(first)
                .filter(|_| !self.session.greek_word_is_a_command(first))
                .unwrap_or_else(|| first.to_ascii_lowercase());
            // A typed command drops a paste still waiting for the clipboard (a typed paste is held anew below).
            if !first.is_empty() && !self.paste.running {
                self.paste.cancel();
            }
            // A user alias typed alone routes as its command does: an alias of HATCH opens the Hatch
            // dialog, typed as is or with the Greek layout active. With more on the line
            // (`KR P ANSI31`) it goes to the engine, which runs the command with those inputs.
            let alone = text.split_whitespace().nth(1).is_none();
            let name = if alone {
                cadcraft_engine::cmd::file::user_alias_command(first)
                    .or_else(|| cadcraft_engine::cmd::file::user_alias_command(&name))
                    .unwrap_or(name)
            } else {
                name
            };
            let rename_with_inputs = !alone && matches!(name.as_str(), "rename" | "ren");
            if !first.is_empty() && !json_form && !rename_with_inputs && menus::run_ui_command(self, &name, &Value::Null).is_some() {
                // With no file system (the web) a typed `OPEN plan.dxf` can only show the picker:
                // say the name was not used rather than drop it unseen. `name` is the command as it
                // dispatched, so `ΟΠΕΝ plan.dxf` (the Greek layout) is reported too.
                if self.services.no_file_system
                    && name.trim_start_matches(['_', '.']) == "open"
                    && let Some(file) = text.trim_start().get(first.len()..).and_then(open_arg)
                {
                    self.session.echo(crate::tf!("There is no file system here to open {file} from; choose the file instead.", file = file));
                }
                return None;
            }
            // A bare PASTECLIP, PASTEBLOCK or PASTEORIG reads the system clipboard first.
            if text.trim() == first && clipboard::defer(self, &cadcraft_engine::cmd::resolve_alias(&name), Some(text)) {
                return None;
            }
        }
        let r = self.session.cmdline(text);
        self.sync_bars();
        let e = match (r, fallback) {
            (Ok(()), _) => return None,
            (Err(cadcraft_engine::EngineError::UnknownCommand(_)), Some(f)) => return self.cmdline(f),
            (Err(e), _) => e.to_string(),
        };
        self.session.echo(e.clone());
        Some(e)
    }

    /// Apply a menu bar / tool bar change MENUBAR or TOOLBAR asked for, and report the bars shown.
    fn sync_bars(&mut self) {
        let b = std::mem::take(&mut self.session.bars_request);
        if let Some(on) = b.menubar {
            self.ui.in_window_menu = on;
        }
        if let Some(show) = b.toolbar {
            self.ui.show_toolbar = show;
        }
        self.session.bars_shown = cadcraft_engine::cmd::interface::InterfaceBars { menubar: self.ui.in_window_menu, toolbar: self.ui.show_toolbar };
    }

    /// The theme the interface shows now (the choice resolved against the OS appearance).
    pub fn shown_theme(&self) -> egui::Theme {
        self.shown_theme.unwrap_or_else(|| self.ui.theme.resolve(None))
    }

    /// Whether the interface shows animation effects now (the choice resolved against the OS
    /// setting).
    pub fn shows_animations(&self) -> bool {
        self.ui.animations.resolve(self.system_animations)
    }

    /// Preferences kept across restarts, as JSON for the host's storage ([`PREFS_KEY`]).
    pub fn prefs_json(&self) -> String {
        let mut prefs = json!({
            "theme": self.ui.theme.as_str(),
            "animations": self.ui.animations.as_str(),
            "interfaceLanguage": self.ui.interface_language.code(),
            "saveFormat": self.ui.save_format.as_str(),
            "saveVersion": self.ui.save_version,
            "quickcalc": self.quickcalc.prefs(),
        });
        if self.spacemouse.settings != spacemouse::Settings::default() {
            prefs["spacemouse"] = json!(self.spacemouse.settings);
        }
        if !self.ui.hatch_patterns.is_empty() {
            prefs["hatchPatterns"] = json!(self.ui.hatch_patterns);
        }
        if !self.ui.recent_files.is_empty() {
            prefs["recentFiles"] = json!(self.ui.recent_files);
        }
        if let Some(dir) = &self.ui.last_lisp_dir {
            prefs["lispDir"] = json!(dir);
        }
        if let Some(dir) = self.ui.last_pgp_dir.as_deref().filter(|d| !d.is_empty()) {
            prefs["lastPgpDir"] = json!(dir);
        }
        if !self.ui.shortcuts.is_empty() {
            prefs["shortcuts"] = json!(self.ui.shortcuts);
        }
        prefs.to_string()
    }

    /// Restore preferences saved by [`Self::prefs_json`]; unknown or malformed values are ignored.
    pub fn load_prefs(&mut self, json: &str) {
        let Ok(v) = serde_json::from_str::<Value>(json) else { return };
        if let Some(patterns) = v["hatchPatterns"].as_object() {
            for (name, text) in patterns {
                if let Some(text) = text.as_str()
                    && self
                        .session
                        .execute("hatch.patterns", &json!({"text":text}))
                        .ok()
                        .is_some_and(|v| v["added"].as_array().is_some_and(|a| a.iter().any(|n| n.as_str() == Some(name))))
                {
                    self.ui.hatch_patterns.insert(name.clone(), text.to_owned());
                }
            }
        }
        if let Some(calculator) = v.get("quickcalc") {
            self.quickcalc.load_prefs(calculator);
        }
        if let Some(prefs) = v.get("spacemouse") {
            self.spacemouse.load_prefs(prefs);
        }
        if let Some(t) = v.get("theme").and_then(Value::as_str).and_then(theme::ThemePref::parse) {
            self.ui.theme = t;
        }
        if let Some(a) = v.get("animations").and_then(Value::as_str).and_then(animation::AnimationPref::parse) {
            self.ui.animations = a;
        }
        if let Some(l) = v.get("interfaceLanguage").and_then(Value::as_str).and_then(i18n::Preference::parse) {
            self.ui.interface_language = l;
        }
        if let Some(f) = v.get("saveFormat").and_then(Value::as_str).and_then(SaveFormat::parse) {
            self.ui.save_format = f;
        }
        if let Some(v) = v.get("saveVersion").and_then(Value::as_str).and_then(SaveVersion::parse) {
            self.ui.save_version = v.year().to_string();
        }
        if let Some(files) = v.get("recentFiles").and_then(Value::as_array) {
            self.ui.recent_files = files.iter().filter_map(Value::as_str).filter(|p| !p.is_empty()).take(RECENT_FILES).map(str::to_string).collect();
        }
        if let Some(dir) = v.get("lispDir").and_then(Value::as_str).filter(|d| !d.is_empty()) {
            self.ui.last_lisp_dir = Some(dir.to_string());
        }
        if let Some(dir) = v.get("lastPgpDir").and_then(Value::as_str).filter(|d| !d.is_empty()) {
            self.ui.last_pgp_dir = Some(dir.to_string());
        }
        if let Some(keys) = v.get("shortcuts").filter(|k| k.is_object()) {
            self.ui.shortcuts = keys::from_prefs(keys);
        }
    }

    /// Whether the window may answer a request for the system clipboard (Edit > Paste) later than
    /// the next frame, as native Wayland does; elsewhere it never does ([`clipboard::Paste::set_late_answers`]).
    pub fn set_clipboard_late_answers(&mut self, late: bool) {
        self.paste.set_late_answers(late);
    }

    /// Make the system cursor the interface default (`on`) and turn it on; saved preferences and
    /// resets never turn it off then.
    pub fn set_system_cursor_default(&mut self, on: bool) {
        self.system_cursor_default = on;
        if on {
            self.ui.system_cursor = true;
        }
    }

    /// Tell the interface whether the host has a native menu bar. Where it has none, the
    /// in-window menu is the only menu, so it is shown and a reset keeps it.
    pub fn set_native_menus(&mut self, on: bool) {
        self.native_menus = on;
        if !on {
            self.ui.in_window_menu = true;
        }
    }

    pub fn set_status(&mut self, s: impl Into<String>) {
        self.status = Some((s.into(), now_ms()));
    }

    /// Cancel queued/in-flight screenshots (host exit). Late callbacks write nothing.
    pub fn cancel_screenshots(&mut self) {
        capture::cancel_all(self);
    }

    /// Open the drawing at `path`. Natively the file is read on a worker thread while an
    /// "Opening ..." card shows ([`opening`]); [`Self::finish_opening`] adds it when ready. On the
    /// web it opens at once. An already open drawing is selected without re-reading it, retaining
    /// its unsaved edits and view; window drops and Open Recent use this same entry point.
    pub fn open_path(&mut self, path: &Path) {
        // A LISP file (dropped on the window): loaded as APPLOAD loads it.
        if is_lisp_file(path) {
            match cadcraft_engine::lisp::builtins::read_text_file(path) {
                Some(text) => self.load_lisp(&path.to_string_lossy(), &text),
                None => self.open_failed(format!("APPLOAD: can't read {}", path.display())),
            }
            return;
        }
        if self.select_open_drawing(path) {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.opening.start(path);
        }
        #[cfg(target_arch = "wasm32")]
        {
            let r = match path.to_str() {
                Some(text) => self.run("open", json!({ "path": text })),
                None => Err(format!("open: {}: the path is not valid Unicode", path.display())),
            };
            self.opened(r);
        }
    }

    /// OPEN typed at the command line with the file to open (`OPEN C:\plans\big.dwg`, or the JSON
    /// form with only a path, `open {"path": "…"}`): read in the background as File ▸ Open reads it
    /// ([`Self::open_path`]), so a large drawing doesn't freeze the window. False, and the line runs
    /// as before, for anything else: other parameters (`data`), a LISP file, and on the web, which
    /// has no threads. Only the keyboard's Enter calls this; programmatic calls (the control
    /// channel, MCP, scripts, LISP) keep getting their answer at once.
    pub(crate) fn open_typed(&mut self, line: &str) -> bool {
        let Some(path) = typed_open_path(line).filter(|p| !is_lisp_file(p)) else { return false };
        self.open_path(Path::new(&path));
        true
    }

    /// Add the files whose background read has finished; report the ones that failed as a failed
    /// OPEN is reported. Called every frame.
    pub fn finish_opening(&mut self) {
        for (path, outcome) in self.opening.poll() {
            // A drawing may have been opened or saved at this path while the read was pending.
            if self.select_open_drawing(&path) {
                continue;
            }
            // A recent file that is gone can never be opened again: drop it from the list. A path
            // whose existence can't be checked (a folder that denies access) stays.
            if outcome.is_err() && matches!(path.try_exists(), Ok(false)) {
                let path = path.to_string_lossy();
                self.ui.recent_files.retain(|p| *p != path);
            }
            let r = match outcome {
                Ok(f) => self.session.finish_open(f).map_err(|e| e.to_string()),
                Err(e) => Err(e),
            };
            if let Err(e) = &r {
                self.session.echo(e.clone());
            }
            self.opened(r);
        }
    }

    /// Cancel the drawings being read in the background (the Opening card's Cancel, or Esc with
    /// nothing else to cancel): nothing they read is added, the recent files stay as they are, and
    /// the command line and status bar say which open was cancelled. False when none was being read.
    pub fn cancel_opening(&mut self) -> bool {
        let cancelled = self.opening.cancel_all();
        let Some(first) = cancelled.first() else { return false };
        let name = |p: &Path| p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().to_string();
        for p in &cancelled {
            self.session.echo(crate::tf!("Open cancelled: {file}", file = name(p)));
        }
        let status = match cancelled.len() {
            1 => crate::tf!("Open cancelled: {file}", file = name(first)),
            n => crate::tf!("Open cancelled: {file} and {count} more", file = name(first), count = n - 1),
        };
        self.opening.note_cancelled(status.clone());
        self.set_status(status);
        true
    }

    /// Reuse the existing document through the normal tab-switch command, including symlink paths.
    fn select_open_drawing(&mut self, path: &Path) -> bool {
        let existing = self.session.docs.iter().position(|d| d.path.as_deref().is_some_and(|p| opening::same_path(Path::new(p), path)));
        let Some(index) = existing else { return false };
        match self.run("document.switch", json!({"index": index})) {
            Ok(_) => {
                self.ui.start_tab = false;
                if let Some(path) = self.session.docs.get(index).and_then(|d| d.path.clone()) {
                    self.remember_recent(path);
                }
            }
            Err(error) => self.open_failed(error),
        }
        true
    }

    /// Load a LISP file: its routine runs and may wait for the user (APPLOAD typed or from the
    /// menu runs this way too).
    fn load_lisp(&mut self, name: &str, text: &str) {
        if let Err(e) = self.session.lisp_load(name, text, false) {
            self.session.echo(e.to_string());
        }
    }

    /// The largest file [`Self::open_bytes`] opens. A drawing opened from its contents (the
    /// browser, where files have no path) is held in memory several times over while it is decoded,
    /// so it is capped below the DWG reader's own limit instead of running out of memory.
    pub const MAX_OPEN_BYTES: u64 = 256 << 20;

    /// Why a `len`-byte file called `name` is too large for [`Self::open_bytes`], if it is.
    pub fn open_size_error(name: &str, len: u64) -> Option<String> {
        (len > Self::MAX_OPEN_BYTES).then(|| {
            format!(
                "Open: {name} is {:.1} MB, larger than the {} MB CADCraft opens in the browser",
                len as f64 / 1048576.0,
                Self::MAX_OPEN_BYTES >> 20
            )
        })
    }

    /// Open a drawing from its contents where there is no path to open (on the web: the file
    /// picker, a dropped file). Runs OPEN with `{data, name}` as [`Self::open_path`] runs it with
    /// `{path}`; failures show on the command line and in the status bar.
    pub fn open_bytes(&mut self, name: &str, bytes: &[u8]) {
        if let Some(e) = Self::open_size_error(name, bytes.len() as u64) {
            return self.open_failed(e);
        }
        if is_lisp_file(name) {
            return self.load_lisp(name, &String::from_utf8_lossy(bytes));
        }
        let data = cadcraft_engine::cmd::file::base64_encode(bytes);
        let r = self.run("open", json!({ "data": data, "name": name }));
        self.opened(r);
    }

    /// Report a file that could not be opened before OPEN ran (unreadable, too large) as a failed
    /// OPEN is reported: on the command line and in the status bar.
    pub fn open_failed(&mut self, e: impl Into<String>) {
        let e = e.into();
        self.open_error = Some(e.clone());
        self.session.echo(e.clone());
        self.set_status(e);
    }

    /// Why the last drawing could not be opened, once. A shell that is driven from outside -- the
    /// web build in a page that sent the drawing (#1603) -- reports it to whoever sent it; the
    /// status bar and command line are no use to them. A drawing that opens afterwards clears it,
    /// so a shell that reads it only after a later open succeeds isn't told that open failed; a
    /// shell that wants every failure reads it after each open.
    pub fn take_open_error(&mut self) -> Option<String> {
        self.open_error.take()
    }

    fn opened(&mut self, r: Result<Value, String>) {
        match r {
            Err(e) => {
                self.open_error = Some(e.clone());
                self.set_status(e);
            }
            Ok(v) => {
                // The latest open succeeded: an earlier failure nobody read yet is not its result.
                self.open_error = None;
                self.ui.start_tab = false;
                // A drawing that opened on the view it was saved at keeps it (#1626); one too large
                // for a view keeps the view OPEN left, which already said so (#3812).
                let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
                self.canvas.zoom_pending = !flag("saved_view") && !flag("view_refused");
                let doc = v.get("index").and_then(Value::as_u64).and_then(|i| self.session.docs.get(usize::try_from(i).ok()?));
                if let Some(path) = doc.and_then(|d| d.path.clone()) {
                    self.remember_recent(path);
                }
                // A partial read (DWG records left out) shows in the status bar too, not only on
                // the command line.
                if let Some(w) = v.get("warnings").and_then(Value::as_array).and_then(|w| w.first()).and_then(Value::as_str) {
                    self.set_status(w.to_string());
                }
                // A dynamic block's own drawing: ask whether to open it in the Block Editor.
                if self.session.state().is_ok_and(|st| cadcraft_engine::blockedit::has_authoring_elements(&st.doc)) {
                    self.ui.dialog = Some("authoring".into());
                }
            }
        }
    }

    /// Put `path` first in File ▸ Open Recent and on the Start page.
    fn remember_recent(&mut self, path: String) {
        let recent = &mut self.ui.recent_files;
        recent.retain(|p| *p != path);
        recent.insert(0, path);
        recent.truncate(RECENT_FILES);
    }

    /// Consume asynchronous work on every logic callback, including hidden `run_logic` ticks.
    ///
    /// Consume-based queues and screenshot settlement run on **every** call, whichever pass
    /// delivers it. Frame work (LISP progress, autosave, close requests, screenshot issuance
    /// pacing, hidden repaints) runs once per host frame: eframe calls `App::logic` inside every
    /// pass of a multi-pass frame, and also on hidden logic-only ticks where no pass runs and the
    /// pass index is zero. `current_pass_index() == 0` is therefore the frame guard: true on the
    /// first pass and every hidden tick, false on later passes.
    pub fn logic(&mut self, ctx: &egui::Context) {
        file_provider_app::tick(self);
        // Consume-based queues: each item is handled once, whichever callback delivers it. A
        // reply arriving during a later pass is never starved until the next frame.
        self.drain_control(ctx);
        self.finish_pick(ctx);
        self.finish_opening();
        // Finishing an open switches to the new drawing.
        capture::note_identity(self, ctx);
        capture::drain(self, ctx);
        self.gpu_fault_tick(ctx);
        managers::plot_window_resume(self, ctx);
        hatchdlg::resume(self);
        wblock::resume(self);
        // What follows is frame work, once per layout frame or hidden tick.
        if ctx.current_pass_index() != 0 {
            return;
        }
        if self.restore_modifiers.is_some() {
            ctx.request_repaint();
        }
        // A long AutoLISP routine runs one bounded slice per frame, including hidden web/native
        // ticks; it must not depend on a paint or `RequestPaintWhileHidden`.
        // An agent's routine keeps its folders from its first slice on, also when the request that
        // started it ran earlier in this same call (`drain_control`), after the frame's roots were
        // taken (`guarded_logic`). A routine without agent roots runs as before.
        match self.agent_input_roots.clone() {
            Some(roots) => cadcraft_engine::file_access::confine(Some(&roots), || self.session.lisp_tick()),
            None => self.session.lisp_tick(),
        }
        // Commands the control channel (desktop `--control` and the web page API) queued while
        // the routine yielded run now that its frame work has ended, each as its own undo step.
        self.drain_deferred(ctx);
        // Time-based and idempotent by its own deadline; keeps autosave alive while hidden.
        self.autosave_tick(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        updates_ui::tick(self, ctx);
        if !self.synthetic.is_empty() || self.synthetic_injected {
            request_paint_while_hidden(ctx);
        }
        if self.session.lisp_busy() || self.opening.busy() {
            request_paint_while_hidden(ctx);
        }
        capture::request_hidden_paint(self, ctx);
    }

    /// Queue keys typed in a floating panel's own OS window (craft-ui's
    /// `DockOutput::forwarded_events` and `forwarded_modifiers`) for the main window's next
    /// input. egui gives each OS window only its own input, and the shortcuts, the command line
    /// and the canvas all read the main window's, so the keys go in there as if typed in it.
    pub fn forward_native_input(&mut self, ctx: &egui::Context, events: Vec<egui::Event>, modifiers: Option<egui::Modifiers>) {
        if events.is_empty() {
            return;
        }
        self.forwarded.extend(events);
        if modifiers.is_some() {
            self.forwarded_modifiers = modifiers;
        }
        if self.restore_modifiers.is_none() {
            self.restore_modifiers = Some(ctx.input(|i| i.modifiers));
        }
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    /// Whether a modal dialog is up: the "Save changes?" prompt, the lossy-save warning, the changed-file question or Drawing Recovery. The
    /// floating panels' own OS windows take no input meanwhile (egui's `Modal` blocks only the
    /// main window). The app's other dialogs are ordinary windows that leave the drawing usable.
    pub fn shows_modal(&self) -> bool {
        self.close_prompt().is_some() || self.save_loss.is_some() || self.save_changed.is_some() || !self.recovery.items.is_empty()
    }

    /// Input hook: refresh the raw surface snapshot, put in keys forwarded from floating panels'
    /// OS windows, and release at most one synthetic batch.
    ///
    /// Eframe keeps the unused `RawInput` across hidden logic-only ticks, so a batch already in
    /// the buffer is never injected again; the next batch waits for a real `ui` pass to consume
    /// the previous one.
    pub fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        capture::note_raw_geometry(self, ctx, raw);
        // The forwarded window's modifiers hold for the frame its keys go in (Shift+Copy is
        // COPYBASE); the next frame puts the main window's back, before its own changes.
        if !self.forwarded.is_empty() {
            // A modifier the main window changed meanwhile is the one to put back.
            if let Some(own) = raw.events.iter().rev().find_map(|event| match event {
                egui::Event::ModifiersChanged(modifiers) => Some(*modifiers),
                _ => None,
            }) {
                self.restore_modifiers = Some(own);
            }
            if let Some(modifiers) = self.forwarded_modifiers.take() {
                raw.events.push(egui::Event::ModifiersChanged(modifiers));
            }
            raw.events.append(&mut self.forwarded);
        } else if let Some(modifiers) = self.restore_modifiers.take() {
            raw.events.insert(0, egui::Event::ModifiersChanged(modifiers));
        }
        if self.synthetic_injected || self.synthetic.is_empty() {
            return;
        }
        let n = match self.synthetic.first() {
            Some(egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }) => 1,
            _ => self.synthetic.iter().position(|e| matches!(e, egui::Event::Key { pressed: false, .. })).map_or(self.synthetic.len(), |i| i + 1),
        };
        if let Some(egui::Event::PointerMoved(p) | egui::Event::PointerButton { pos: p, .. }) = self.synthetic.first() {
            raw.events.push(egui::Event::PointerMoved(*p));
        }
        // A synthetic click holds its Shift/Ctrl (Shift+click a grip); the next move lets go.
        match self.synthetic.first() {
            Some(egui::Event::PointerButton { modifiers, .. }) => raw.events.push(egui::Event::ModifiersChanged(*modifiers)),
            Some(egui::Event::PointerMoved(_)) => raw.events.push(egui::Event::ModifiersChanged(egui::Modifiers::default())),
            _ => {}
        }
        let n = n.min(self.synthetic.len());
        raw.events.extend(self.synthetic.drain(..n));
        self.synthetic_injected = true;
    }

    /// Lay out the whole window. This is the only place with a real UI pass.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let first_pass = ctx.current_pass_index() == 0;
        if first_pass {
            self.ui_frame_begin(ui);
        } else {
            // A second pass must render the state the first pass produced. egui's raw input is
            // empty there, but the smoothed scroll delta can persist; never pan/zoom twice.
            ctx.input_mut(|input| {
                input.smooth_scroll_delta = egui::Vec2::ZERO;
                input.raw.events.retain(|event| !matches!(event, egui::Event::MouseWheel { .. } | egui::Event::Zoom(_)));
            });
        }
        // The settled geometry and ppp of this pass, before drawing and after the frame's saved
        // interface zoom was applied (egui applies a new zoom at the start of a pass).
        capture::note_pass_geometry(self, &ctx);
        i18n::with_language(self.language(), || self.draw(ui));
        if first_pass {
            // The batch reached an actual Ui callback; a discarded pass still consumed it.
            self.synthetic_injected = false;
        }
        // `will_rerun` is false on the settled (final) pass of a frame, whether the frame is
        // single-pass or the second pass after a layout discard; a pass that will run again is skipped.
        if !craft_ui::runtime::frame::will_rerun(&ctx) {
            self.ui_frames = self.ui_frames.saturating_add(1);
            capture::issue(self, &ctx);
        }
    }

    /// Frame-only work, run from the first real UI pass (never from a hidden logic tick).
    fn ui_frame_begin(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        let language = self.language();
        let generation = cadcraft_fonts::ttf::generation();
        if self.fonts_language != Some(language) || self.fonts_generation != Some(generation) {
            if self.fonts_language != Some(language) {
                drawing_fonts::install(ctx);
            }
            theme::install_fonts(ctx, language);
            self.fonts_language = Some(language);
            self.fonts_generation = Some(generation);
        }
        // The AccessKit root carries the language the interface is actually shown in; egui copies
        // it onto the root node at the end of the pass.
        if self.shown_language != Some(language) {
            ctx.set_language(Some(language.to_string()));
            self.shown_language = Some(language);
        }
        // Resolved every frame, so a System choice follows the OS appearance live (winit and the
        // browser report changes as input); the saved choice itself never changes here.
        let shown = self.ui.theme.resolve(ctx.system_theme());
        theme::set_active(shown);
        theme::set_canvas(self.options.canvas());
        let follows_system = self.ui.theme == theme::ThemePref::System;
        if self.shown_theme != Some(shown) || self.shown_follows_system != follows_system {
            theme::apply(ctx, shown, follows_system);
            self.shown_theme = Some(shown);
            self.shown_follows_system = follows_system;
        }
        // Resolved every frame too, so a System choice follows the OS setting live.
        let animate = self.shows_animations();
        if self.shown_animations != Some(animate) {
            animation::apply(ctx, animate);
            self.shown_animations = Some(animate);
        }
        if !animate {
            animation::unsmooth_scroll(ctx);
        }
        // Wait for the frame cap on a painted pass, where a wait cannot delay a hidden tick.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(cap) = &mut self.frame_cap {
            cap.wait();
        }
        panel_state::migrate(ui);
        self.ui_input(ctx);
    }

    /// Input-derived work, once per layout frame.
    fn ui_input(&mut self, ctx: &egui::Context) {
        menus::alt_shows_menu_bar(self, ctx);
        menus::shortcuts(self, ctx);
        self.zoom_keys(ctx, egui::ViewportId::ROOT);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
            for file in dropped {
                let path = file.path();
                if !path.as_os_str().is_empty() {
                    self.open_path(path);
                }
            }
        }
        if !self.synthetic.is_empty() {
            ctx.request_repaint();
        }
    }

    /// Draw one UI pass: title/toolbar, optional menu/status bar/file tabs, the standalone tool-set strip when a drawing is shown but Tool Sets is not docked, docking or the start page, and the floating overlays; record `frame_ms`. Runs on every pass, including one egui later discards.
    fn draw(&mut self, ui: &mut egui::Ui) {
        let t0 = now_ms();
        if ui.ctx().current_pass_index() == 0 {
            self.esc_owned = self.had_keyboard || cmdline::esc_owned(self, ui.ctx());
        }
        self.sync_bars();
        control::begin_frame(ui.ctx());
        let t = theme::Tokens::get();
        self.follow_title_bar(ui.ctx());
        chrome::title_and_toolbar(self, ui);
        if self.ui.in_window_menu {
            menus::menu_bar(self, ui);
        }
        if self.ui.show_status_bar {
            chrome::status_bar(self, ui);
        }
        if self.ui.show_file_tabs {
            chrome::file_tabs(self, ui);
        }
        let has_doc = !self.session.docs.is_empty() && !self.ui.start_tab;
        if has_doc && !self.ui.show_toolsets {
            palettes::toolsets_strip(self, ui);
        }
        self.canvas.esc_used = false;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
            if has_doc {
                docking::show(self, ui);
            } else {
                self.canvas.shown = None;
                chrome::start_page(self, ui);
            }
        });
        if !has_doc {
            cmdline::start_page_escape(self, ui.ctx());
        }
        if let Some(had_keyboard) = self.opening.show(ui.ctx()) {
            self.cancel_opening();
            // The Cancel button goes with the card: the keyboard goes back to the drawing.
            if had_keyboard && has_doc {
                ui.ctx().memory_mut(|m| m.request_focus(framework::drawing_id()));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        updates_ui::show(self, ui.ctx());
        dialogs::show(self, ui.ctx());
        palettes::patterns::prompt_picker(self, ui.ctx());
        closing::prompt(self, ui.ctx());
        save_loss::prompt(self, ui.ctx());
        save_changed::prompt(self, ui.ctx());
        autosave::show(self, ui.ctx());
        autosave::gpu_notice(self, ui.ctx());
        autosave::failure_notice(self, ui.ctx());
        self.run_framework_dialogs(ui);
        // Last, so the edges' resize cursors win over the drawing area's.
        window_edges::show(ui.ctx());
        self.had_keyboard = framework::widget_has_keyboard(ui.ctx());
        self.frame_ms = now_ms() - t0;
    }

    /// Drain each queued control request at most once, dispatch it to `control::handle` or
    /// `capture::admit`, note the resulting capture identity and request a repaint. A drawing
    /// command that arrives while a LISP routine yields, or behind one already held, is held.
    fn drain_control(&mut self, ctx: &egui::Context) {
        self.drain_agents(ctx);
        let Some(rx) = self.control_rx.take() else { return };
        while let Ok(req) = rx.try_recv() {
            self.answer_control(ctx, req, None);
        }
        self.control_rx = Some(rx);
    }

    /// The agent link's requests, each held to the agent folders ([`agents::Agents::roots`]).
    #[cfg(not(target_arch = "wasm32"))]
    fn drain_agents(&mut self, ctx: &egui::Context) {
        let requests = self.agents.sync(ctx);
        if requests.is_empty() {
            return;
        }
        let roots = self.agents.roots();
        for req in requests {
            self.answer_control(ctx, req, Some(&roots));
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn drain_agents(&mut self, _: &egui::Context) {}

    /// Run a control request now, or hold it when it changes the drawing behind an already held
    /// one or while a LISP routine yields.
    fn answer_control(
        &mut self,
        ctx: &egui::Context,
        req: ControlRequest,
        roots: Option<&std::sync::Arc<cadcraft_engine::file_access::AutomationRoots>>,
    ) {
        // The engine decides what would change the drawing ([`control::drawing_command`]): a
        // drawing command's undo step, and the commands that change drawing state with no step of
        // their own (U, UNDO, REDO, MREDO, a viewport's stored view), must not join the routine's.
        if let Some((spec, own_step)) = control::drawing_command(&self.session, &req) {
            let command = spec.id;
            // Cancelled clients leave no work to hold; prune before deciding whether there is room.
            self.prune_deferred();
            // Only a request with a `PendingReply` (the desktop `--control` server and the web
            // page API) can wait: its client can cancel it, and this queue can tell it `not-run`.
            // Agent-link requests are already claimed by their server, so they get an immediate
            // `not-run` answer instead of an unobservable late run.
            //
            // A routine that is yielding gives the frames its work, so a request can wait. A
            // routine at real input needs an answer first; say busy rather than feed it the
            // command's tokens or hold the transport past its timeout. A command accepted while
            // an earlier one waits keeps its place behind it, even if the routine ended meanwhile:
            // `drain_deferred` is what releases that order.
            //
            // A person's own undoable command at a clean keyword wait takes the input instead
            // ([`cadcraft_engine::Session::lisp_takes_its_own_step`]): it runs now, in its own undo
            // step, and the routine's prompt is put back after it. A request already held keeps
            // its place, so nothing overtakes it.
            //
            // A routine that the command holds, paused in it or answering its prompt, is ended
            // by the undo routes themselves, as `engine.execute` does: they settle the answer or
            // cancel the command before performing the requested Undo or Redo. A routine yielding
            // on its own is still held, and one at a prompt of its own is told the request did not
            // run.
            let behind = !self.deferred.is_empty();
            let ends = spec.ends_running_command && self.session.lisp_held_by_command();
            let waits = self.session.lisp_busy() && !ends;
            let blocked = self.session.lisp_running() && !ends && !own_step;
            if roots.is_none() && (waits || !blocked) && (behind || (waits && !own_step)) {
                if self.deferred.len() >= control::MAX_DEFERRED {
                    let _ = req.reply.send(control::full_reply(command));
                    return;
                }
                let held_bytes: usize = self.deferred.iter().map(|held| held.bytes).sum();
                let budget = control::MAX_DEFERRED_BYTES.saturating_sub(held_bytes);
                let Some(bytes) = control::request_bytes(&req, budget) else {
                    let _ = req.reply.send(control::full_reply(command));
                    return;
                };
                if let Some(target) = DeferredTarget::current(&self.session) {
                    self.deferred.push(DeferredControl { command, request: req, target, bytes });
                } else {
                    // No drawing to hold it for: do not let it run while the routine owns input.
                    let _ = req.reply.send(control::busy_reply(command));
                }
                return;
            } else if behind || blocked {
                // A held command cannot be overtaken, and a routine at its own prompt cannot take
                // a command's tokens: both are told the request did not run.
                let _ = req.reply.send(control::busy_reply(command));
                return;
            }
        }
        self.run_control(ctx, req, roots);
    }

    /// Drop held requests whose client gave up (a timeout or a dropped reply). The order of the
    /// rest is unchanged.
    fn prune_deferred(&mut self) {
        self.deferred.retain(|held| !held.request.cancelled());
    }

    /// Run the drawing commands the control channel held while a LISP routine yielded, now that it
    /// has ended. They run in acceptance order, and each is dispatched through [`Self::run_control`],
    /// which asks the engine again with the request's parameters: its drawing, its client's timeout
    /// and its command gates are read at dispatch, not only when the request was accepted.
    fn drain_deferred(&mut self, ctx: &egui::Context) {
        self.prune_deferred();
        if self.deferred.is_empty() {
            return;
        }
        if self.session.lisp_running() {
            // The routine reached a prompt of its own: nothing queued may answer it, and the
            // client is told the request did not run, so it may retry after the input.
            if self.session.lisp_busy() {
                return;
            }
            for held in std::mem::take(&mut self.deferred) {
                let _ = held.request.reply.send(control::busy_reply(held.command));
            }
            return;
        }
        for held in std::mem::take(&mut self.deferred) {
            let target = DeferredTarget::current(&self.session);
            if target.as_ref() != Some(&held.target) {
                let reason = match target {
                    Some(target) if target.uid == held.target.uid && target.block != held.target.block => "the Block Editor changed",
                    _ => "the drawing changed or the editing context switched",
                };
                let message = format!("`{}` did not run: {reason} while the request was waiting", held.command);
                let _ = held.request.reply.send(control::not_run(message));
                continue;
            }
            self.run_control(ctx, held.request, None);
        }
    }

    /// Run one control request, with `roots` in force while it runs, and send its reply (a
    /// screenshot's once captured). A request whose transport gave up stays unrun.
    fn run_control(
        &mut self,
        ctx: &egui::Context,
        req: ControlRequest,
        roots: Option<&std::sync::Arc<cadcraft_engine::file_access::AutomationRoots>>,
    ) {
        // Timed out or dropped while held: the client was told it did not run (#345).
        if !req.begin() {
            return;
        }
        let reply = req.reply.clone();
        match cadcraft_engine::file_access::confine(roots, || control::handle(self, ctx, &req)) {
            control::Outcome::Done(v) => {
                let _ = reply.send(v);
            }
            control::Outcome::Screenshot { path } => capture::admit(self, ctx, path, reply),
        }
        // Input the agent queued, or a LISP routine it started that goes on in later frames' slices,
        // stays held to its folders.
        if roots.is_some() && (!self.synthetic.is_empty() || self.session.lisp_running()) {
            self.agent_input_roots = roots.cloned();
        }
        // A command can switch drawings or move the focus; a screenshot queued before it must
        // see that transition even if a later command returns to the same drawing.
        capture::note_identity(self, ctx);
        ctx.request_repaint();
    }
}

/// Ask for a painted frame while no frame is being painted. Native eframe honours the viewport
/// command; the pinned web runner logs it as unhandled, so web only schedules a repaint (hidden
/// work still advances from `logic`).
fn request_paint_while_hidden(ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
    ctx.request_repaint();
}

/// Monotonic milliseconds since the first call, on native and web (`performance.now` on wasm).
/// Durations (screenshot deadlines, status expiry, frame timings) must not follow the wall clock.
pub fn now_ms() -> f64 {
    static START: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(web_time::Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// A LISP source file, by its name.
fn is_lisp_file(name: impl AsRef<Path>) -> bool {
    name.as_ref().extension().is_some_and(|e| e.eq_ignore_ascii_case("lsp"))
}

/// The file an `OPEN <path>` or `open {"path": "…"}` line names ([`CadApp::open_typed`]). `None`
/// for other lines, JSON with other keys, and on the web.
fn typed_open_path(line: &str) -> Option<String> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    open_line_path(line)
}

/// The file an `OPEN <path>` or `open {"path": "…"}` line names, on every target.
fn open_line_path(line: &str) -> Option<String> {
    let (name, rest) = line.trim().split_once(char::is_whitespace)?;
    if !name.trim_start_matches(['_', '.']).eq_ignore_ascii_case("open") {
        return None;
    }
    open_arg(rest)
}

/// The file the rest of an OPEN line (`<path>` or `{"path": "…"}`) names.
fn open_arg(rest: &str) -> Option<String> {
    let rest = rest.trim();
    let path = if rest.starts_with('{') {
        let v: Value = serde_json::from_str(rest).ok()?;
        let o = v.as_object().filter(|o| o.len() == 1)?;
        o.get("path")?.as_str()?.to_string()
    } else {
        rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(rest).to_string()
    };
    (!path.trim().is_empty()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use theme::{ThemePref, Tokens};

    fn app() -> CadApp {
        CadApp::new(Session::empty(), Services::default())
    }

    /// One real UI frame, with the OS reporting `system` as its appearance.
    fn frame(app: &mut CadApp, ctx: &egui::Context, system: Option<egui::Theme>) {
        let mut raw = egui::RawInput { system_theme: system, ..Default::default() };
        app.raw_input_hook(ctx, &mut raw);
        app.before_input(ctx);
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    }

    /// Frames until the interface fonts have every glyph of `text` (the on-demand loader adds the
    /// face for a script after the frame that draws it), at most about five seconds.
    fn fonts_show(a: &mut CadApp, ctx: &egui::Context, text: &str) -> bool {
        for _ in 0..500 {
            frame(a, ctx, None);
            if ctx.fonts_mut(|f| f.has_glyphs(&theme::body(), text)) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    /// A Latin-named drawing in an English interface with a Hangul layer name: the app's own
    /// frames draw the name and the on-demand loader (`SystemCandidates`) registers a covering
    /// font, when one is installed on this machine, without the font stack being installed again.
    #[test]
    fn a_layer_name_brings_the_font_its_script_needs() {
        let mut a = app();
        a.session.new_drawing(false);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut a, &ctx, None);
        assert_eq!(a.fonts_language, Some("en"));
        assert!(craft_ui::fonts::on_demand_registered(&ctx).is_empty(), "no on-demand font before drawing non-Latin text");
        let installed_generation = a.fonts_generation;
        if let Some(d) = a.session.docs.first_mut() {
            let mut doc = (*d.doc).clone();
            if let Some(l) = doc.layers.first_mut() {
                l.name = "도면 레이어".into();
            }
            d.doc = std::sync::Arc::new(doc);
        }
        let name = "도면 레이어";
        let needs_on_demand = ctx.fonts_mut(|f| !f.has_glyphs(&theme::body(), name));
        let has_hangul = craft_ui::fonts::FontCandidates::files(&craft_ui::fonts::SystemCandidates, "Hang", None).into_iter().any(|p| p.is_file());
        if has_hangul {
            assert!(fonts_show(&mut a, &ctx, name), "the layer name shows its characters, not boxes");
            if needs_on_demand {
                assert!(!craft_ui::fonts::on_demand_registered(&ctx).is_empty(), "drawing the Hangul layer name registers an on-demand font");
            }
            assert_eq!(a.fonts_generation, installed_generation, "the font stack is not installed again for a name");
        }
    }

    /// One real UI frame whose first pass asks egui for a second layout pass, as a popup or a
    /// changed layout does.
    fn two_pass_frame(app: &mut CadApp, ctx: &egui::Context) {
        let mut discard = true;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.logic(ui.ctx());
            if std::mem::take(&mut discard) {
                ui.ctx().request_discard("test: force a second pass");
            }
            app.ui(ui);
        });
        out.textures_delta.clear();
    }

    /// Eframe runs `App::logic` inside every pass of a multi-pass frame. Frame work (here one
    /// AutoLISP slice) belongs to the frame, not to a pass.
    #[test]
    fn a_two_pass_frame_runs_frame_logic_once() {
        use cadcraft_engine::lisp::value::Value;

        let routine = "(setq cc-two 0) (while (< cc-two 400000) (setq cc-two (1+ cc-two)))";
        let start = |app: &mut CadApp| {
            let started = app.session.lisp_eval(routine, false, false, Vec::new()).expect("the routine starts");
            assert!(started.is_none(), "a non-blocking routine yields before finishing");
            assert!(app.session.lisp_busy());
        };
        let mut single = CadApp::new(Session::new(), Services::default());
        let mut twice = CadApp::new(Session::new(), Services::default());
        start(&mut single);
        start(&mut twice);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut single, &ctx, None);
        two_pass_frame(&mut twice, &ctx);
        let counter = |app: &CadApp| match app.session.lisp_var("CC-TWO") {
            Value::Int(n) => n,
            other => panic!("CC-TWO is {other:?}, not an integer"),
        };
        assert!(counter(&single) > 0, "the frame ran the first slice");
        assert_eq!(counter(&twice), counter(&single), "the second pass did not run a second slice");
        assert_eq!(twice.session.lisp_busy(), single.session.lisp_busy(), "the same amount of the routine ran");
    }

    /// A control request is consumed once per frame, not once per pass.
    #[test]
    fn a_two_pass_frame_executes_a_control_request_once() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = CadApp::new(Session::new(), Services::default()).with_control(rx);
        let (request, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 0.0], [10.0, 0.0]] } }));
        tx.send(request).expect("the request is queued");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        two_pass_frame(&mut app, &ctx);
        let entities = app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default();
        assert_eq!(entities, 1, "one command ran once, in the first pass");
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
    }

    /// A drawing command from the desktop control channel waits while a routine yields, then runs
    /// as its own undo step once the frames finish the routine.
    #[test]
    fn control_line_waits_for_a_yielding_routine_and_keeps_its_undo_step() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.LINE" '(0 20) '(10 20) "") (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy(), "the routine gave the interface a frame");
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 30.0], [10.0, 30.0]] } }));
        app.answer_control(&egui::Context::default(), req, None);
        assert_eq!(app.deferred.len(), 1, "the drawing command waited, not started");
        assert_eq!(reply.try_reply(), None, "the client gets no reply before the routine ends");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..100 {
            app.logic(&ctx);
            if app.deferred.is_empty() {
                break;
            }
        }
        assert!(app.deferred.is_empty(), "the request ran once the routine ended");
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
        let lines = |a: &CadApp| a.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default();
        assert_eq!(lines(&app), 4, "the routine's two lines and the queued line");
        app.session.execute("u", &json!({})).unwrap();
        assert_eq!(lines(&app), 3, "U takes the queued line, not the routine's");
        app.session.execute("u", &json!({})).unwrap();
        assert_eq!(lines(&app), 1, "the routine's two lines are one step");
    }

    /// A command that arrives while the routine waits for its own point is refused busy, not
    /// queued or fed to the prompt, so its coordinates cannot become the routine's point.
    #[test]
    fn control_line_at_a_routines_point_prompt_is_busy_and_not_queued() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.cmdline(r#"(progn (setq p (getpoint "Point: ")) (princ))"#).unwrap();
        assert!(app.session.lisp_running());
        assert!(!app.session.lisp_busy(), "the routine waits for its own point");
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 30.0], [10.0, 30.0]] } }));
        app.answer_control(&egui::Context::default(), req, None);
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], false, "{reply}");
        assert!(reply["error"].as_str().is_some_and(|e| e.contains("busy")), "{reply}");
        assert_eq!(reply["state"], "not-run", "the transport may retry it");
        assert!(app.deferred.is_empty(), "the prompt took no queued command");
        assert_eq!(app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default(), 0);
        assert!(app.session.lisp_running(), "the routine still waits");
        assert!(app.session.prompt_text().contains("Point"), "{}", app.session.prompt_text());
    }

    #[test]
    fn review_a_new_control_command_at_a_point_wait_does_not_join_the_held_queue() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.cmdline(r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i))) (getpoint "Point: "))"#).unwrap();
        assert!(app.session.lisp_busy());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (older, older_reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0, 30], [10, 30]] } }));
        app.answer_control(&ctx, older, None);
        assert_eq!(app.deferred.len(), 1);
        // The routine reaches its prompt between requests, before the app has drained the held queue.
        app.session.lisp_run_until_input();
        assert!(app.session.prompt_text().contains("Point"), "{}", app.session.prompt_text());
        let (later, later_reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0, 40], [10, 40]] } }));
        app.answer_control(&ctx, later, None);
        assert_eq!(app.deferred.len(), 1, "the point prompt refuses the later request at admission");
        let reply = later_reply.try_reply().expect("an immediate refusal");
        assert_eq!(reply["state"], "not-run", "{reply}");
        app.session.cmdline("2,3").unwrap();
        app.drain_deferred(&ctx);
        assert_eq!(older_reply.wait(Duration::from_secs(1))["ok"], true);
        assert_eq!(app.session.doc().unwrap().entity_count(), 1, "only the earlier request ran");
    }

    /// A request's command is the first of `command` and `id` that is a string, as dispatch reads
    /// it: a `null` in `command` must not hide a string `id`, or admission would let a drawing
    /// command through that dispatch then runs while a routine owns the drawing.
    #[test]
    fn control_admission_reads_the_command_as_dispatch_does() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.cmdline(r#"(progn (setq p (getpoint "Point: ")) (princ))"#).unwrap();
        assert!(app.session.lisp_running() && !app.session.lisp_busy(), "the routine waits for its own point");
        let request = json!({ "command": null, "id": "line", "params": { "points": [[0.0, 30.0], [10.0, 30.0]] } });
        let (req, reply) = ControlRequest::new("engine.execute", request.clone());
        app.answer_control(&egui::Context::default(), req, None);
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(reply["state"], "not-run", "the transport may retry it");
        assert_eq!(app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default(), 0, "the line did not run");
        assert!(app.session.lisp_running(), "the routine still waits");
        // The same request names LINE by its `id` once the routine has been cancelled.
        app.session.cancel();
        let (req, reply) = ControlRequest::new("engine.execute", request);
        app.answer_control(&egui::Context::default(), req, None);
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default(), 1);
    }

    /// A drawing command that arrives while the routine waits at a keyword prompt runs at once, in
    /// its own undo step, with the routine's prompt untouched: no reply is held, and the keyword
    /// still answers the routine after it.
    #[test]
    fn control_move_at_a_clean_keyword_wait_is_its_own_step_and_keeps_the_prompt() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 2.0], [10.0, 2.0]] })).unwrap();
        let handle = app.session.doc().unwrap().model.iter().next().map(|e| e.handle).unwrap();
        let undo = app.session.state().unwrap().undo.len();
        app.session.cmdline(r#"(progn (initget "Forward") (getkword "Direction: ") (princ))"#).unwrap();
        assert!(app.session.lisp_keyword_wait(), "the routine waits at its keyword");
        let prompt = app.session.prompt_text();
        let (req, reply) =
            ControlRequest::new("engine.execute", json!({ "command": "move", "params": { "handles": [handle.hex()], "delta": [0.0, 3.0] } }));
        app.answer_control(&egui::Context::default(), req, None);
        assert!(app.deferred.is_empty(), "the command ran now, not held");
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(app.session.prompt_text(), prompt, "the routine's keyword prompt is untouched");
        assert_eq!(app.session.state().unwrap().undo.len(), undo + 1, "MOVE is a step of its own");
        assert!(app.session.lisp_running() && !app.session.lisp_busy(), "the routine still waits");
        app.session.cmdline("Forward").unwrap();
        assert!(!app.session.lisp_running(), "the keyword answered the routine");
        app.session.execute("u", &json!({})).unwrap();
        assert_eq!(app.session.state().unwrap().undo.len(), undo, "U takes the move back in its own step");
    }

    /// BSAVEAS writes the edited block into the drawing, so a control request for it is held
    /// while the routine yields (and runs afterwards), and is told busy at a prompt of the
    /// routine's own; the routine keeps the editor and the block as they were.
    #[test]
    fn control_bsaveas_waits_for_a_yielding_routine_and_is_busy_at_its_prompt() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        let handle = app.session.doc().unwrap().model.iter().next().map(|e| e.handle).unwrap();
        app.session.execute("block", &json!({ "name": "K", "base": [0.0, 0.0], "handles": [handle.hex()], "keep": "delete" })).unwrap();
        app.session.execute("bedit", &json!({ "name": "K" })).unwrap();
        app.session.execute("line", &json!({ "points": [[0.0, 3.0], [3.0, 3.0]] })).unwrap();
        assert!(app.session.state().unwrap().block_unsaved(), "the edit is not saved yet");
        let block_len = |a: &CadApp| a.session.state().unwrap().drawing().block("K").map_or(0, |b| b.entities.len());
        let saved_len = block_len(&app);
        let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq i 0) (while (< i 600000) (setq i (1+ i))) (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy(), "the routine gave the interface a frame");
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "bsaveas", "params": { "name": "Second" } }));
        app.answer_control(&egui::Context::default(), req, None);
        assert_eq!(app.deferred.len(), 1, "the save waited, not started");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..100 {
            app.logic(&ctx);
            if app.deferred.is_empty() {
                break;
            }
        }
        assert!(app.deferred.is_empty(), "the request ran once the routine ended");
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(app.session.state().unwrap().drawing().block("Second").is_some(), "the held save made the block");
        assert_eq!(block_len(&app), saved_len, "block K keeps what BSAVE saved");
        // At a prompt of the routine's own the same request is not run or held.
        app.session.cmdline(r#"(progn (setq p (getpoint "Point: ")) (princ))"#).unwrap();
        assert!(app.session.lisp_running() && !app.session.lisp_busy(), "the routine waits for its own point");
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "bsaveas", "params": { "name": "Third" } }));
        app.answer_control(&egui::Context::default(), req, None);
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], false, "{reply}");
        assert!(reply["error"].as_str().is_some_and(|e| e.contains("busy")), "{reply}");
        assert!(app.deferred.is_empty(), "the prompt took no queued command");
        assert!(app.session.state().unwrap().drawing().block("Third").is_none(), "the refused save made no block");
        assert!(app.session.state().unwrap().block_edit.is_some(), "the editor stayed open");
        assert!(app.session.lisp_running(), "the routine still waits");
    }

    /// A request held while the routine yields keeps its place: one accepted after it is held
    /// behind it too, neither answers the routine's keyword prompt, and both are answered
    /// `not-run` in acceptance order.
    #[test]
    fn a_held_control_command_keeps_its_place_at_a_clean_keyword_wait() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        let routine = r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (initget "Forward") (getkword "Direction: "))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy(), "the routine gave the interface a frame");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (first, first_reply) =
            ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 30.0], [10.0, 30.0]] } }));
        app.answer_control(&ctx, first, None);
        let (second, second_reply) =
            ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 40.0], [10.0, 40.0]] } }));
        app.answer_control(&ctx, second, None);
        assert_eq!(app.deferred.len(), 2, "the second waits behind the first");
        assert_eq!(app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default(), 0, "neither ran");
        for _ in 0..200 {
            if !app.session.lisp_busy() {
                break;
            }
            app.logic(&ctx);
        }
        assert!(app.session.lisp_keyword_wait(), "the routine waits at its keyword: {:?}", app.session.prompt_text());
        for reply in [first_reply, second_reply] {
            let reply = reply.wait(Duration::from_secs(1));
            assert_eq!(reply["ok"], false, "{reply}");
            assert_eq!(reply["state"], "not-run", "{reply}");
        }
        assert_eq!(app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default(), 0, "no queued command answered the prompt");
        assert!(app.session.lisp_running(), "the routine still waits for its keyword");
    }

    /// Opening the Block Editor while a command waits refuses it with an explanation of the
    /// editor change. The command never creates a layout in that scope.
    #[test]
    fn a_held_layout_command_is_refused_after_the_routine_opens_the_block_editor() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        let handle = app.session.doc().unwrap().model.iter().next().map(|e| e.handle).unwrap();
        app.session.execute("block", &json!({ "name": "K", "base": [0.0, 0.0], "handles": [handle.hex()], "keep": "delete" })).unwrap();
        let layouts = app.session.doc().unwrap().layouts.len();
        let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.BEDIT" "K") (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy());
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "layout.new", "params": { "name": "During" } }));
        app.answer_control(&egui::Context::default(), req, None);
        assert_eq!(app.deferred.len(), 1);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..100 {
            app.logic(&ctx);
            if app.deferred.is_empty() {
                break;
            }
        }
        assert!(app.deferred.is_empty(), "the request was dispatched");
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], false, "{reply}");
        assert!(reply["error"].as_str().is_some_and(|e| e.contains("Block Editor")), "{reply}");
        assert_eq!(app.session.doc().unwrap().layouts.len(), layouts, "no layout was created in the editor");
    }

    /// A held command whose transport timed out is not run late: the routine finishes with only
    /// its own lines.
    #[test]
    fn a_timed_out_held_control_command_does_not_run_late() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.LINE" '(0 20) '(10 20) "") (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy());
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 30.0], [10.0, 30.0]] } }));
        app.answer_control(&egui::Context::default(), req, None);
        let reply = reply.wait(Duration::ZERO);
        assert_eq!(reply, json!({"ok": false, "error": "timeout", "state": "not-run"}));
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..100 {
            app.logic(&ctx);
            if !app.session.lisp_running() {
                break;
            }
        }
        assert!(!app.session.lisp_running(), "the routine finished");
        assert!(app.deferred.is_empty(), "the cancelled request was pruned");
        assert_eq!(
            app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default(),
            3,
            "the seed and the routine's two lines, not the timed-out line"
        );
    }

    /// A control request that writes a layout viewport's stored view waits while a routine yields,
    /// as a drawing command does: the viewport keeps its twist and the routine its steps, and the
    /// request runs once the routine ends.
    #[test]
    fn control_view_set_waits_for_a_yielding_routine_and_keeps_the_viewport() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let twist = |a: &mut CadApp| a.session.execute("view.get", &json!({})).unwrap()["twist"].as_f64().unwrap();
        let lines = |a: &CadApp| a.session.doc().unwrap().model.handles().len();
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        app.session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let r = app.session.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
        app.session.execute("mspace", &json!({ "handle": r["viewports"][0].clone() })).unwrap();
        let before = twist(&mut app);
        let undo = app.session.state().unwrap().undo.len();
        let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.LINE" '(0 20) '(10 20) "") (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy(), "the routine gave the interface a frame");
        let (req, reply) =
            ControlRequest::new("engine.execute", json!({ "command": "view.set", "params": { "center": [0.0, 0.0], "height": 5.0, "twist": 30.0 } }));
        app.answer_control(&egui::Context::default(), req, None);
        assert_eq!(app.deferred.len(), 1, "the viewport write waited, not started");
        assert!((twist(&mut app) - before).abs() < 1e-9, "the viewport kept its twist while the request waited");
        assert_eq!(app.session.state().unwrap().undo.len(), undo, "no step was recorded");
        assert_eq!(reply.try_reply(), None, "the client gets no reply before the routine ends");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..100 {
            app.logic(&ctx);
            if app.deferred.is_empty() {
                break;
            }
        }
        assert!(app.deferred.is_empty(), "the request ran once the routine ended");
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!((twist(&mut app) - 30.0).abs() < 1e-9, "the viewport took the twist: {reply}");
        assert_eq!(lines(&app), 3, "the seed and the routine's two lines");
        app.session.execute("u", &json!({})).unwrap();
        assert!((twist(&mut app) - before).abs() < 1e-9, "U takes the viewport's step back");
        app.session.execute("u", &json!({})).unwrap();
        assert_eq!(lines(&app), 1, "the next U takes the routine's step");
    }

    /// A control U waits while a routine yields instead of taking back the routine's step; once
    /// the routine ends it runs and takes that step back.
    #[test]
    fn control_undo_waits_for_a_yielding_routine_and_takes_back_its_step() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let lines = |a: &CadApp| a.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default();
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.LINE" '(0 20) '(10 20) "") (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy(), "the routine gave the interface a frame");
        let undo = app.session.state().unwrap().undo.len();
        let (req, reply) = ControlRequest::new("command", json!({ "command": "u" }));
        app.answer_control(&egui::Context::default(), req, None);
        assert_eq!(app.deferred.len(), 1, "U waited for the routine");
        assert_eq!(lines(&app), 2, "nothing was taken back while the routine owned the drawing");
        assert_eq!(app.session.state().unwrap().undo.len(), undo, "no step was taken or added");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..100 {
            app.logic(&ctx);
            if app.deferred.is_empty() {
                break;
            }
        }
        assert!(app.deferred.is_empty(), "U ran once the routine ended");
        assert_eq!(reply.wait(Duration::from_secs(1))["ok"], true);
        assert_eq!(lines(&app), 1, "U took back the routine's step");
    }

    /// A command a routine pauses in is not an independent routine: a control U runs at once, as
    /// `engine.execute` does, cancels that command and takes back only the routine's step. It is
    /// not held, so the queue keeps its order and the client gets its answer.
    #[test]
    fn control_undo_ends_a_command_a_routine_paused_in() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let lines = |a: &CadApp| a.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default();
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        app.session.cmdline(r#"(command "_.LINE" "0,10" "10,10" pause)"#).unwrap();
        assert!(app.session.lisp_paused_in_command(), "the routine waits in the command: {:?}", app.session.prompt_text());
        assert_eq!(lines(&app), 2, "the seed and the routine's first segment");
        let (req, reply) = ControlRequest::new("command", json!({ "command": "undo" }));
        app.answer_control(&egui::Context::default(), req, None);
        assert!(app.deferred.is_empty(), "the paused command did not hold the request");
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["undone"], json!(["LISP"]), "{reply}");
        assert_eq!(lines(&app), 1, "the routine's step is taken back");
        assert!(app.session.running.is_none() && !app.session.lisp_running(), "the command and its routine ended");
    }

    /// A control U requested ahead of later input in the same batch is not deferred when a
    /// yielding LISP expression answers LINE's prompt: it ends that command first, in order.
    #[test]
    fn review_control_undo_ends_a_line_answered_by_lisp_before_later_input() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let lines = |a: &CadApp| a.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default();
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        app.session.start("line").unwrap();
        app.session.cmdline("(progn (setq i 0) (while (< i 600000) (setq i (1+ i))) '(10.0 10.0))").unwrap();
        assert!(app.session.lisp_answers_prompt(), "the expression's value answers LINE's point prompt");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (undo, undo_reply) = ControlRequest::new("engine.execute", json!({ "command": "u" }));
        app.answer_control(&ctx, undo, None);
        assert!(app.deferred.is_empty(), "U ends the command it is asked to undo, in order");
        let reply = undo_reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(app.session.running.is_none() && !app.session.lisp_running(), "U ended LINE and its answer");
        let before = lines(&app);
        let (input, input_reply) = ControlRequest::new("cmdline.input", json!({ "text": "0,0" }));
        app.answer_control(&ctx, input, None);
        let input_reply = input_reply.wait(Duration::from_secs(1));
        assert_eq!(lines(&app), before, "the later input did not answer the ended command: {input_reply}");
    }

    /// While the routine waits for its own point, a viewport write is told it did not run instead
    /// of being queued: the prompt takes no command, and the viewport keeps its twist.
    #[test]
    fn control_view_set_at_a_routines_point_prompt_is_busy_and_not_queued() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let twist = |a: &mut CadApp| a.session.execute("view.get", &json!({})).unwrap()["twist"].as_f64().unwrap();
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let r = app.session.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
        app.session.execute("mspace", &json!({ "handle": r["viewports"][0].clone() })).unwrap();
        let before = twist(&mut app);
        app.session.cmdline(r#"(progn (setq p (getpoint "Point: ")) (princ))"#).unwrap();
        assert!(app.session.lisp_running() && !app.session.lisp_busy(), "the routine waits for its own point");
        let prompt = app.session.prompt_text();
        let (req, reply) =
            ControlRequest::new("engine.execute", json!({ "command": "view.set", "params": { "center": [0.0, 0.0], "height": 5.0, "twist": 30.0 } }));
        app.answer_control(&egui::Context::default(), req, None);
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], false, "{reply}");
        assert!(reply["error"].as_str().is_some_and(|e| e.contains("busy")), "{reply}");
        assert_eq!(reply["state"], "not-run", "the transport may retry it: {reply}");
        assert!(app.deferred.is_empty(), "the prompt took no queued request");
        assert!((twist(&mut app) - before).abs() < 1e-9, "the viewport kept its twist");
        assert_eq!(app.session.prompt_text(), prompt, "the routine's prompt is untouched");
        assert!(app.session.lisp_running(), "the routine still waits");
    }

    /// A control ZOOM Previous is a drawing change on the Model tab, where the view's twist is kept
    /// in the drawing: while a routine yields the request is held and nothing is put back, and it runs
    /// only once the routine ends, at dispatch, putting the previous twist back. While the routine
    /// waits for its own point it is answered `not-run` and runs nothing.
    #[test]
    fn control_zoom_previous_waits_for_a_yielding_routine_and_puts_the_twist_back_after() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let untiled = |a: &CadApp| {
            a.session
                .state()
                .ok()
                .and_then(|st| st.doc.vports.iter().find(|c| c.is_active()).and_then(|c| c.tiles.first()).map(|t| t.twist))
                .unwrap_or(0.0)
        };
        let history = |a: &CadApp| a.session.state().map(|st| st.view_history.len()).unwrap_or_default();
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        app.session.execute("view.set", &json!({ "center": [0.0, 0.0], "height": 10.0, "twist": 30.0 })).unwrap();
        assert!((untiled(&app) - 30.0f64.to_radians()).abs() < 1e-9, "the Model tab keeps its twist in the drawing");
        let recorded = history(&app);
        assert!(recorded >= 1, "VIEW SET records the view it replaced");
        let routine = r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.LINE" '(0 10) '(10 10) "") (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy(), "the routine gave the interface a frame");
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "zoom", "params": { "mode": "previous" } }));
        app.answer_control(&egui::Context::default(), req, None);
        assert_eq!(app.deferred.len(), 1, "the previous view waited: it writes the untiled twist");
        assert!((untiled(&app) - 30.0f64.to_radians()).abs() < 1e-9, "nothing was put back while it waited");
        assert_eq!(history(&app), recorded, "the held request popped no history");
        assert_eq!(reply.try_reply(), None, "the client gets no reply before the routine ends");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..100 {
            app.logic(&ctx);
            if app.deferred.is_empty() {
                break;
            }
        }
        assert!(app.deferred.is_empty(), "the request ran once the routine ended");
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(untiled(&app).abs() < 1e-9, "the previous view's twist is the drawing's now: {reply}");
        assert_eq!(history(&app), recorded - 1, "the dispatched request popped the recorded view");
    }

    /// While the routine waits for its own point, the control ZOOM Previous is `not-run`, not held:
    /// its prompt takes no command, and neither the twist nor the history moves.
    #[test]
    fn control_zoom_previous_is_not_run_at_a_routines_point_prompt() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let untiled = |a: &CadApp| {
            a.session
                .state()
                .ok()
                .and_then(|st| st.doc.vports.iter().find(|c| c.is_active()).and_then(|c| c.tiles.first()).map(|t| t.twist))
                .unwrap_or(0.0)
        };
        let history = |a: &CadApp| a.session.state().map(|st| st.view_history.len()).unwrap_or_default();
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        app.session.execute("view.set", &json!({ "center": [0.0, 0.0], "height": 10.0, "twist": 30.0 })).unwrap();
        let recorded = history(&app);
        app.session.cmdline(r#"(progn (setq p (getpoint "Point: ")) (princ))"#).unwrap();
        assert!(app.session.lisp_running() && !app.session.lisp_busy(), "the routine waits for its own point");
        let prompt = app.session.prompt_text();
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "zoom", "params": { "mode": "previous" } }));
        app.answer_control(&egui::Context::default(), req, None);
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(reply["state"], "not-run", "the transport may retry it: {reply}");
        assert!(app.deferred.is_empty(), "the prompt took no queued request");
        assert!((untiled(&app) - 30.0f64.to_radians()).abs() < 1e-9, "the untiled twist was not written");
        assert_eq!(history(&app), recorded, "the history was not popped");
        assert_eq!(app.session.prompt_text(), prompt, "the routine's prompt is untouched");
        assert!(app.session.lisp_running(), "the routine still waits");
    }

    /// A held command does not run in a drawing that became active while it waited.
    #[test]
    fn a_held_control_command_does_not_run_in_another_drawing() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        let routine = r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.LINE" '(0 10) '(10 10) "") (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy());
        let (req, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 30.0], [10.0, 30.0]] } }));
        app.answer_control(&egui::Context::default(), req, None);
        app.session.new_drawing(false);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for _ in 0..100 {
            app.logic(&ctx);
            if app.deferred.is_empty() {
                break;
            }
        }
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], false, "{reply}");
        assert!(reply["error"].as_str().is_some_and(|e| e.contains("drawing changed")), "{reply}");
        assert_eq!(reply["state"], "not-run");
        assert_eq!(app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default(), 0);
    }

    #[test]
    fn review_deferred_line_does_not_run_after_switching_away_and_back() {
        use std::time::Duration;

        let mut app = CadApp::new(Session::new(), Services::default());
        let a = app.session.new_drawing(false);
        let b = app.session.new_drawing(false);
        app.session.execute("document.switch", &json!({ "index": a })).unwrap();
        let uid = app.session.state().unwrap().uid;
        app.session.cmdline(r#"(progn (repeat 600000 (setq i 1)) (princ))"#).unwrap();
        assert!(app.session.lisp_busy());

        let ctx = egui::Context::default();
        let (line, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0, 30], [10, 30]] } }));
        app.answer_control(&ctx, line, None);
        assert_eq!(app.deferred.len(), 1);
        for index in [b, a] {
            let (request, switched) = ControlRequest::new("engine.execute", json!({ "command": "document.switch", "params": { "index": index } }));
            app.answer_control(&ctx, request, None);
            assert_eq!(switched.wait(Duration::from_secs(1))["ok"], true);
            assert_eq!(app.session.active, index);
        }

        assert_eq!(app.session.state().unwrap().uid, uid);
        app.session.lisp_run_until_input();
        app.drain_deferred(&ctx);
        let response = reply.wait(Duration::from_secs(1));
        assert_eq!(response["state"], "not-run", "{response}");
        assert!(app.session.doc().unwrap().model.is_empty());
    }

    #[test]
    fn review_deferred_line_runs_after_closing_an_inactive_drawing() {
        use std::time::Duration;

        for close_index in [0, 2] {
            let mut app = CadApp::new(Session::empty(), Services::default());
            app.session.new_drawing(false);
            let active = app.session.new_drawing(false);
            app.session.new_drawing(false);
            app.session.execute("document.switch", &json!({ "index": active })).unwrap();
            let uid = app.session.state().unwrap().uid;
            let doc_epoch = app.session.doc_epoch;
            app.session.cmdline(r#"(progn (repeat 600000 (setq i 1)) (princ))"#).unwrap();
            assert!(app.session.lisp_busy());

            let ctx = egui::Context::default();
            let (line, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0, 30], [10, 30]] } }));
            app.answer_control(&ctx, line, None);
            assert_eq!(app.deferred.len(), 1);

            let (close, closed) = ControlRequest::new("engine.execute", json!({ "command": "close", "params": { "index": close_index } }));
            app.answer_control(&ctx, close, None);
            assert_eq!(closed.wait(Duration::from_secs(1))["ok"], true);
            assert_eq!(app.session.state().unwrap().uid, uid);
            assert_ne!(app.session.doc_epoch, doc_epoch);
            assert!(!app.session.lisp_running());

            app.drain_deferred(&ctx);
            let response = reply.wait(Duration::from_secs(1));
            assert_eq!(response["ok"], true, "closing tab {close_index}: {response}");
            assert_eq!(app.session.doc().unwrap().model.len(), 1);
        }
    }

    #[test]
    fn review_deferred_view_does_not_run_in_a_different_model_tile() {
        use std::time::Duration;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("-vports", &json!({ "option": "2" })).unwrap();
        assert_eq!(app.session.model_tiles().len(), 2);
        app.session.cmdline(r#"(progn (repeat 600000 (setq i 1)) (princ))"#).unwrap();
        assert!(app.session.lisp_busy());

        let ctx = egui::Context::default();
        let (view, reply) =
            ControlRequest::new("engine.execute", json!({ "command": "view.set", "params": { "center": [0, 0], "height": 10, "twist": 30 } }));
        app.answer_control(&ctx, view, None);
        assert_eq!(app.deferred.len(), 1);
        let (tile, activated) = ControlRequest::new("engine.execute", json!({ "command": "vports.activate", "params": { "index": 2 } }));
        app.answer_control(&ctx, tile, None);
        assert_eq!(activated.wait(Duration::from_secs(1))["ok"], true);
        assert!(app.session.model_tiles()[1].active);
        let before = app.session.state().unwrap().view().twist;

        app.session.lisp_run_until_input();
        app.drain_deferred(&ctx);
        let response = reply.wait(Duration::from_secs(1));
        assert_eq!(response["state"], "not-run", "{response}");
        assert!((app.session.state().unwrap().view().twist - before).abs() < 1e-9, "the active tile did not change");
    }

    #[test]
    fn a_held_control_command_does_not_run_in_the_block_editor_opened_by_lisp() {
        use std::time::Duration;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let handle = app.session.doc().unwrap().model.iter().next().unwrap().handle;
        app.session.execute("block", &json!({ "name": "K", "base": [0, 0], "handles": [handle.hex()], "keep": "delete" })).unwrap();
        let uid = app.session.state().unwrap().uid;
        app.session.cmdline(r#"(progn (repeat 600000 (setq i 1)) (command "_.BEDIT" "K") (princ))"#).unwrap();
        assert!(app.session.lisp_busy());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (request, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0, 30], [10, 30]] } }));
        app.answer_control(&ctx, request, None);
        assert_eq!(app.deferred.len(), 1);
        app.session.lisp_run_until_input();
        assert_eq!(app.session.state().unwrap().block_editor(), Some("K"));
        assert_eq!(app.session.state().unwrap().uid, uid, "the editor shares the host's drawing id");
        let before = app.session.doc().unwrap().model.len();
        app.drain_deferred(&ctx);
        let reply = reply.wait(Duration::from_secs(1));
        assert_eq!(reply["state"], "not-run", "{reply}");
        assert_eq!(app.session.doc().unwrap().model.len(), before);
    }

    /// A drawing command accepted while a routine yields keeps its place: a later command, even
    /// one that arrives after Escape ended the routine and before the first tick releases the
    /// queue, does not overtake it. Inspection still runs at once.
    #[test]
    fn a_control_command_accepted_before_escape_keeps_its_place() {
        use std::time::Duration;

        use crate::control::ControlRequest;

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        app.session.execute("line", &json!({ "points": [[0.0, 0.0], [10.0, 0.0]] })).unwrap();
        let routine = r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i))) (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy(), "the routine gave the interface a frame");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (a, a_reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 30.0], [10.0, 30.0]] } }));
        app.answer_control(&ctx, a, None);
        assert_eq!(app.deferred.len(), 1, "A waits for the routine");
        // Inspection is not a drawing command: it runs at once, ahead of A, without disturbing it.
        let (inspect, inspect_reply) = ControlRequest::new("drawing.inspect", json!({}));
        app.answer_control(&ctx, inspect, None);
        assert_eq!(inspect_reply.wait(Duration::from_secs(1))["ok"], true);
        assert_eq!(app.deferred.len(), 1, "inspection did not take A's place");
        // One tick while the routine still yields leaves A where it is.
        app.logic(&ctx);
        assert_eq!(app.deferred.len(), 1, "A still waits after a tick");
        // Escape ends the routine (or its handler) before A gets its turn.
        let (escape, escape_reply) = ControlRequest::new("cmdline.key", json!({ "key": "escape" }));
        app.answer_control(&ctx, escape, None);
        assert_eq!(escape_reply.wait(Duration::from_secs(1))["ok"], true);
        assert!(!app.session.lisp_running(), "Escape cancelled the routine");
        // B arrives before the next tick: it is later than A and waits behind it.
        let (b, b_reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 40.0], [10.0, 40.0]] } }));
        app.answer_control(&ctx, b, None);
        assert_eq!(app.deferred.len(), 2, "B queues behind the command accepted before it");
        app.drain_deferred(&ctx);
        assert!(app.deferred.is_empty(), "both commands ran in order");
        assert_eq!(a_reply.wait(Duration::from_secs(1))["ok"], true);
        assert_eq!(b_reply.wait(Duration::from_secs(1))["ok"], true);
        let ys: Vec<f64> = app
            .session
            .doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                cadcraft_doc::EntityKind::Line(l) => Some(l.a.y),
                _ => None,
            })
            .collect();
        assert_eq!(ys, vec![0.0, 30.0, 40.0], "A drew before B, in acceptance order");
    }

    /// Held requests whose clients gave up are pruned on admission and progress, and the queue
    /// is bounded like both transports (count 64, 512 MiB) instead of growing without limit.
    #[test]
    fn deferred_control_requests_are_pruned_and_bounded() {
        use std::time::Duration;

        use crate::control::{ControlRequest, MAX_DEFERRED};

        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.new_drawing(false);
        let routine = r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i))) (princ))"#;
        app.session.cmdline(routine).unwrap();
        assert!(app.session.lisp_busy(), "the routine gave the interface a frame");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        // Two clients give up while their commands wait; admission of a third prunes both before
        // it decides whether there is room.
        let (gone1, first) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 1.0], [1.0, 1.0]] } }));
        app.answer_control(&ctx, gone1, None);
        let (gone2, second) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 2.0], [1.0, 2.0]] } }));
        app.answer_control(&ctx, gone2, None);
        assert_eq!(app.deferred.len(), 2);
        drop(first);
        drop(second);
        let (live, live_reply) =
            ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 3.0], [1.0, 3.0]] } }));
        app.answer_control(&ctx, live, None);
        assert_eq!(app.deferred.len(), 1, "the cancelled requests were pruned on admission, not kept");
        // Fill the bounded queue with live clients, then one more is answered `not-run`.
        let mut replies = Vec::new();
        while app.deferred.len() < MAX_DEFERRED {
            let y = 10.0 + app.deferred.len() as f64;
            let (held, reply) = ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, y], [1.0, y]] } }));
            app.answer_control(&ctx, held, None);
            replies.push(reply);
        }
        let (overflow, overflow_reply) =
            ControlRequest::new("engine.execute", json!({ "command": "line", "params": { "points": [[0.0, 99.0], [1.0, 99.0]] } }));
        app.answer_control(&ctx, overflow, None);
        assert_eq!(app.deferred.len(), MAX_DEFERRED, "the bound held");
        let reply = overflow_reply.wait(Duration::from_secs(1));
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(reply["state"], "not-run", "the client may retry it later: {reply}");
        // Let the routine finish; every accepted request runs, and the overflow did not.
        for _ in 0..100 {
            app.logic(&ctx);
            if app.deferred.is_empty() {
                break;
            }
        }
        assert!(app.deferred.is_empty(), "the accepted requests left the queue");
        assert_eq!(live_reply.wait(Duration::from_secs(1))["ok"], true);
        for reply in replies {
            assert_eq!(reply.wait(Duration::from_secs(1))["ok"], true);
        }
        let count = app.session.doc().map(cadcraft_doc::Drawing::entity_count).unwrap_or_default();
        assert_eq!(count, MAX_DEFERRED, "every accepted request ran once; the overflow did not");
    }

    /// A hidden logic-only tick runs no frame-only work: `ui_frames` stays 0 and fonts are not installed; a real `Ui` pass advances both.
    #[test]
    fn hidden_logic_does_not_run_frame_only_work() {
        let mut a = app();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        // A logic-only call (what eframe runs for a hidden window) reports pass index zero too.
        a.logic(&ctx);
        assert_eq!(a.ui_frames, 0, "no real Ui callback ran");
        assert_eq!(a.fonts_language, None, "fonts are a frame-only concern");
        frame(&mut a, &ctx, None);
        assert_eq!(a.ui_frames, 1);
        assert!(a.fonts_language.is_some());
    }

    /// Repeated hidden logic-only ticks finish a long Lisp routine (`CC-HIDDEN` reaches 400000) while `ui_frames` stays 0.
    #[test]
    fn hidden_logic_advances_a_long_lisp_routine_without_a_ui_pass() {
        use cadcraft_engine::lisp::value::Value;

        let mut a = CadApp::new(Session::new(), Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let started = a
            .session
            .lisp_eval("(setq cc-hidden 0) (while (< cc-hidden 400000) (setq cc-hidden (1+ cc-hidden)))", false, false, Vec::new())
            .expect("the routine starts");
        assert!(started.is_none(), "a non-blocking routine yields before finishing");
        assert!(a.session.lisp_busy(), "the first slice reached the yield point");
        for _ in 0..2_000 {
            if !a.session.lisp_busy() {
                break;
            }
            // What eframe runs for a hidden window: logic only, no `Ui` callback.
            a.logic(&ctx);
        }
        assert!(!a.session.lisp_busy(), "hidden logic ticks carried the routine to the end");
        assert!(matches!(a.session.lisp_var("CC-HIDDEN"), Value::Int(400_000)));
        assert_eq!(a.ui_frames, 0, "no frame was painted");
    }

    /// An injected synthetic event batch is delivered by the first raw hook, a second raw hook before a real `Ui` pass adds nothing, and a new batch is accepted after that pass.
    #[test]
    fn one_synthetic_batch_waits_for_a_real_ui_pass() {
        let mut a = app();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        a.synthetic.push(egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        let mut first = egui::RawInput::default();
        a.raw_input_hook(&ctx, &mut first);
        assert!(first.events.iter().any(|event| matches!(event, egui::Event::Key { key: egui::Key::A, .. })));
        // A hidden tick (or a second raw hook before the UI) must not append another batch.
        let mut second = egui::RawInput::default();
        a.raw_input_hook(&ctx, &mut second);
        assert!(second.events.is_empty(), "the injected batch is still pending");
        let mut out = ctx.run_ui(first, |ui| {
            a.logic(ui.ctx());
            a.ui(ui);
        });
        out.textures_delta.clear();
        // The batch was consumed by a real Ui callback; a new synthetic event can now be injected.
        a.synthetic.push(egui::Event::Key { key: egui::Key::B, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        let mut third = egui::RawInput::default();
        a.raw_input_hook(&ctx, &mut third);
        assert!(third.events.iter().any(|event| matches!(event, egui::Event::Key { key: egui::Key::B, .. })));
    }

    /// Input an agent queues in the window (`ui.text`, `ui.key`, `ui.click`) is handled frames later,
    /// so the agent folders stay in force until that input has gone through a UI pass; input from
    /// `--control` (no roots) leaves nothing in force.
    #[test]
    fn agent_input_keeps_the_agent_folders_until_it_is_handled() {
        let mut a = app();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (req, _reply) = control::ControlRequest::new("ui.text", json!({"text": "x"}));
        a.answer_control(&ctx, req, None);
        assert!(a.agent_input_roots.is_none(), "--control input is not confined");
        a.synthetic.clear();
        let roots = cadcraft_engine::file_access::AutomationRoots::none();
        let (req, _reply) = control::ControlRequest::new("ui.text", json!({"text": "x"}));
        a.answer_control(&ctx, req, Some(&roots));
        assert!(a.agent_input_roots.is_some(), "in force while the text waits");
        let mut raw = egui::RawInput::default();
        a.raw_input_hook(&ctx, &mut raw);
        let mut out = ctx.run_ui(raw, |ui| {
            a.guarded_logic(ui.ctx());
            a.guarded_ui(ui);
        });
        out.textures_delta.clear();
        assert!(a.agent_input_roots.is_none(), "the text went through a UI pass");

        // A `--control` request in a frame that holds an agent's roots is not held to them.
        let outside = std::env::temp_dir().join(format!("cadcraft-control-unconfined-{}.png", std::process::id()));
        let (req, reply) = control::ControlRequest::new("ui.render", json!({"path": outside.to_string_lossy()}));
        a.session.new_drawing(false);
        cadcraft_engine::file_access::confine(Some(&roots), || a.answer_control(&ctx, req, None));
        assert_eq!(reply.wait(std::time::Duration::from_secs(5))["ok"], true);
        assert!(outside.is_file());
        let _ = std::fs::remove_file(outside);
    }

    /// A routine an agent starts through the agent link, in a frame whose `logic` began with no
    /// agent folders in force, writes nothing outside them in any later slice, the first one of the
    /// same `logic` call included.
    #[test]
    fn an_agents_routine_is_confined_from_the_same_frame_on() {
        use craft_automation::agents::{AgentLink, AgentSwitch, TOKEN_FILE};
        let dir = std::env::temp_dir().join(format!("cadcraft-lisp-same-frame-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("agents");
        std::fs::create_dir_all(&folder).unwrap();
        let outside = dir.join("outside.txt");
        let mut a = app();
        a.session.new_drawing(false);
        let link = AgentLink::new(Some(dir.clone()), "CADCraft test");
        a.agents = agents::Agents::new(link, AgentSwitch::fixed(true, true), Some(dir.clone())).with_default_folder(Some(folder));
        let ctx = egui::Context::default();
        a.logic(&ctx);
        let port = a.agents.status().port.unwrap();
        let token = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap().trim().to_string();
        let path = outside.to_string_lossy().replace('\\', "/");
        let text = format!("(progn (repeat 300000 (setq x 1)) (setq f (open \"{path}\" \"w\")) (if f (close f)) (prompt \"agent-routine-done\"))");
        let agent = std::thread::spawn(move || {
            craft_automation::client::ControlClient::connect(([127, 0, 0, 1], port).into(), &token)
                .map_err(|e| format!("{e:?}"))?
                .call("cmdline.input", json!({"text": text}))
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !agent.is_finished() || a.session.lisp_running() {
            assert!(std::time::Instant::now() < deadline, "the routine never ended");
            // `logic` alone, as `guarded_logic` with no roots taken: only the stored agent roots confine.
            a.logic(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let reply = agent.join().expect("the agent thread");
        assert!(reply.is_ok(), "the window took the request: {reply:?}");
        assert!(a.session.log.iter().any(|l| l.contains("agent-routine-done")), "the routine ran past its file attempt: {:?}", a.session.log);
        assert!(!outside.exists(), "the routine wrote outside the agent folders");
        drop(a);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A LISP routine an agent starts that runs past its first slice goes on in later frames, still
    /// held to the agent folders until it ends.
    #[test]
    fn an_agents_long_lisp_routine_keeps_the_agent_folders() {
        let mut a = app();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        a.session.new_drawing(false);
        let roots = cadcraft_engine::file_access::AutomationRoots::none();
        let (req, _reply) = control::ControlRequest::new("cmdline.input", json!({"text": "(repeat 300000 (setq x 1))"}));
        a.answer_control(&ctx, req, Some(&roots));
        assert!(a.session.lisp_running(), "the routine outlives the request");
        assert!(a.agent_input_roots.is_some(), "and keeps the agent folders");
        for _ in 0..2000 {
            if !a.session.lisp_running() {
                break;
            }
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                a.guarded_logic(ui.ctx());
                a.guarded_ui(ui);
            });
            out.textures_delta.clear();
        }
        assert!(!a.session.lisp_running(), "the routine ended");
        assert!(a.agent_input_roots.is_none(), "then the folders are no longer in force");
    }

    #[test]
    fn theme_choice_persists_and_drives_tokens() {
        let mut a = app();
        assert_eq!(a.ui.theme, ThemePref::Dark, "default keeps today's look");
        assert!(a.run("ui.theme", json!({ "theme": "Purple" })).is_err());
        assert_eq!(a.run("ui.theme", json!({ "theme": "light" })).ok(), Some(json!({ "theme": "light", "shown": "light" })));
        // Saved and restored by the host.
        let mut b = app();
        b.load_prefs(&a.prefs_json());
        assert_eq!(b.ui.theme, ThemePref::Light);
        b.load_prefs("not json");
        b.load_prefs(r#"{"theme": "sepia"}"#);
        assert_eq!(b.ui.theme, ThemePref::Light, "bad prefs are ignored");
        // A fixed choice ignores the OS; the tokens and egui follow the choice.
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut b, &ctx, Some(egui::Theme::Dark));
        assert_eq!(Tokens::get(), Tokens::LIGHT);
        assert_eq!(ctx.theme(), egui::Theme::Light);
        // The menu items reach the same setting; so does `ui.set` (the UiState JSON).
        b.start("ui.theme.dark");
        frame(&mut b, &ctx, Some(egui::Theme::Light));
        assert_eq!(Tokens::get(), Tokens::DARK);
        assert_eq!(ctx.theme(), egui::Theme::Dark);
        let ui: UiState = serde_json::from_value(json!({ "theme": "system" })).unwrap_or_default();
        assert_eq!(ui.theme, ThemePref::System);
    }

    #[test]
    fn system_theme_follows_the_os_live_and_stays_saved_as_system() {
        let mut a = app();
        a.start("ui.theme.system");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut a, &ctx, Some(egui::Theme::Light));
        assert_eq!(Tokens::get(), Tokens::LIGHT);
        assert_eq!(ctx.theme(), egui::Theme::Light);
        frame(&mut a, &ctx, Some(egui::Theme::Dark));
        assert_eq!(Tokens::get(), Tokens::DARK);
        assert_eq!(ctx.theme(), egui::Theme::Dark);
        frame(&mut a, &ctx, None);
        assert_eq!(Tokens::get(), Tokens::of(theme::SYSTEM_FALLBACK), "no OS appearance: the documented fallback");
        assert_eq!(a.ui.theme, ThemePref::System);
        let prefs: Value = serde_json::from_str(&a.prefs_json()).unwrap();
        assert_eq!(prefs["theme"], "system");
    }

    #[test]
    fn system_theme_keeps_egui_on_the_system_preference() {
        let mut a = app();
        a.start("ui.theme.system");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut a, &ctx, Some(egui::Theme::Light));
        // A concrete Light would pin the native window appearance and hide later OS changes.
        assert_eq!(ctx.options(|o| o.theme_preference), egui::ThemePreference::System);
        a.start("ui.theme.dark");
        frame(&mut a, &ctx, Some(egui::Theme::Light));
        assert_eq!(ctx.options(|o| o.theme_preference), egui::ThemePreference::Dark);
        a.start("ui.theme.system");
        frame(&mut a, &ctx, Some(egui::Theme::Light));
        assert_eq!(ctx.options(|o| o.theme_preference), egui::ThemePreference::System);
    }

    #[test]
    fn default_save_format_persists_and_names_new_drawings() {
        let mut a = app();
        assert_eq!(a.ui.save_format, SaveFormat::Dxf, "default keeps DXF, CADCraft's native format");
        assert!(a.run("ui.saveformat", json!({ "format": "pdf" })).is_err());
        assert_eq!(a.run("ui.saveformat", json!({ "format": "DWG" })).ok(), Some(json!({ "saveFormat": "dwg" })));
        assert_eq!(a.run("ui.saveformat", json!({})).ok(), Some(json!({ "saveFormat": "dwg" })), "no format: report it");
        // Saved and restored by the host; bad values are ignored.
        let mut b = app();
        b.load_prefs(&a.prefs_json());
        assert_eq!(b.ui.save_format, SaveFormat::Dwg);
        b.load_prefs(r#"{"saveFormat": "svg"}"#);
        assert_eq!(b.ui.save_format, SaveFormat::Dwg);
        // The menu items reach the same setting, and resetting the palettes keeps it.
        b.start("ui.saveformat.dxf");
        assert_eq!(b.ui.save_format, SaveFormat::Dxf);
        b.start("ui.saveformat.dwg");
        b.start("ui.resetpalettes");
        assert_eq!(b.ui.save_format, SaveFormat::Dwg);
        // Untitled drawings get the format's extension, and so do opened drawings (#2199).
        assert_eq!(SaveFormat::Dwg.suggested_name(Some("Drawing1")), "Drawing1.dwg");
        assert_eq!(SaveFormat::Dxf.suggested_name(Some("Drawing1")), "Drawing1.dxf");
        assert_eq!(SaveFormat::Dwg.suggested_name(Some("Floorplan.dxf")), "Floorplan.dwg");
        assert_eq!(SaveFormat::Dxf.suggested_name(Some("Floorplan.DWG")), "Floorplan.dxf");
        assert_eq!(SaveFormat::Dxf.suggested_name(Some("Floorplan.dxf")), "Floorplan.dxf");
        assert_eq!(SaveFormat::Dwg.suggested_name(Some("Title block.dwt")), "Title block.dwg");
        assert_eq!(SaveFormat::Dwg.suggested_name(Some("v1.2 plan.Dxf")), "v1.2 plan.dwg");
        assert_eq!(SaveFormat::Dwg.suggested_name(Some("平面図.dxf")), "平面図.dwg");
        assert_eq!(SaveFormat::Dwg.suggested_name(Some(".dxf")), ".dxf.dwg", "a dot file has no extension");
        assert_eq!(SaveFormat::Dxf.suggested_name(Some("logo.svg")), "logo.svg", "other files keep their type");
        assert_eq!(SaveFormat::Dwg.suggested_name(None), "Drawing.dwg");
        assert_eq!(SaveFormat::Dwg.suggested_name(Some("  ")), "Drawing.dwg");
        let ui: UiState = serde_json::from_value(json!({ "saveFormat": "dwg" })).unwrap_or_default();
        assert_eq!(ui.save_format, SaveFormat::Dwg);
    }

    #[test]
    fn options_reset_brings_the_interface_back() {
        // Hiding the interface (View/Window toggles) can leave no way back — on Windows the
        // in-window menu bar is the only menu there is. Options > Reset must restore it (#1240).
        let mut a = app();
        a.run("ui.toggle.toolbar", json!({ "on": false })).unwrap();
        a.run("ui.toggle.menubar", json!({ "on": cfg!(target_os = "macos") })).unwrap();
        a.start("ui.hidepalettes");
        assert!(!a.ui.show_toolbar && !a.ui.show_palettes && !a.ui.show_toolsets);
        assert_eq!(a.ui.in_window_menu, cfg!(target_os = "macos"), "the test did not hide the menu bar");
        a.run("options", json!({ "reset": true })).unwrap();
        assert!(a.ui.show_toolbar, "the tool bar is still hidden");
        assert!(a.ui.show_palettes, "the palettes are still hidden");
        assert!(a.ui.show_toolsets);
        assert_eq!(a.ui.in_window_menu, !cfg!(target_os = "macos"), "the menu bar did not come back");
    }

    #[test]
    fn options_reset_keeps_the_menu_where_the_host_has_no_native_one() {
        // With CADCRAFT_NO_NATIVE_MENU=1 the menus stay in the window: the host reports no native
        // menu bar, so the in-window one is the only menu and the reset must leave it (#1240).
        let mut a = app();
        a.set_native_menus(false);
        assert!(a.ui.in_window_menu, "the host's setting did not show the in-window menu");
        a.run("ui.toggle.menubar", json!({ "on": false })).unwrap();
        a.run("options", json!({ "reset": true })).unwrap();
        assert!(a.ui.in_window_menu, "the only menu bar did not come back");
        // Beside a native menu bar, the reset returns to the platform default.
        a.set_native_menus(true);
        a.run("ui.toggle.menubar", json!({ "on": true })).unwrap();
        a.run("options", json!({ "reset": true })).unwrap();
        assert!(!a.ui.in_window_menu, "the in-window menu is not the default beside a native one");
    }

    #[test]
    fn options_reset_keeps_the_users_shortcuts_and_folders() {
        // The reset brings hidden bars back (#1240); it must not also lose the user's own
        // keyboard shortcuts or the folders the file pickers remember.
        let mut a = app();
        a.ui.shortcuts.insert("line".into(), "Ctrl+Shift+L".into());
        a.ui.last_lisp_dir = Some("lisp-folder".into());
        a.ui.last_pgp_dir = Some("pgp-folder".into());
        a.run("ui.toggle.toolbar", json!({ "on": false })).unwrap();
        a.run("options", json!({ "reset": true })).unwrap();
        assert!(a.ui.show_toolbar, "the tool bar is still hidden");
        assert_eq!(a.ui.shortcuts.get("line").map(String::as_str), Some("Ctrl+Shift+L"), "the reset lost a user shortcut");
        assert_eq!(a.ui.last_lisp_dir.as_deref(), Some("lisp-folder"));
        assert_eq!(a.ui.last_pgp_dir.as_deref(), Some("pgp-folder"));
    }
}
