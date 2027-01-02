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
pub const UPDATE_APP: craft::update::app::App = craft::update::app::App {
    icon_png: Some(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.cadcraft.png")),
    accent: Some([0x3e, 0xa6, 0xe8]),
    ..craft::update::suite::CADCRAFT
};

#[cfg(not(target_arch = "wasm32"))]
pub mod agents;
pub mod aliasdlg;
pub mod animation;
pub mod attdefdlg;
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
pub mod qleaderdlg;
// The Find and Replace window behind the FIND command.
pub mod arraydlg;
pub mod finddlg;
pub mod hatchdlg;
mod line_editor;
mod mtext_editor;
mod panel_state;
mod renamedlg;
pub mod spacemouse;
mod stand_in;
pub mod switch;
mod tab_wheel;
// The Edit Text window, opened from the shortcut menu's Edit Text entry.
pub mod textdlg;
// The External References palette.
pub mod xrefs;

pub mod blocks_palette;
// What is told once a picked drawing file is placed.
pub mod placed;

pub mod clipgrips;
pub mod dyngrips;
pub mod dyninput;
pub mod gpu;
pub mod grip_dyn;
pub mod i18n;
pub mod icons;
pub mod imagedlg;
pub mod keys;
pub mod layers;
pub mod layout_mode;
pub mod layout_template;
pub mod laywalkdlg;
mod link_open;
pub mod managers;
pub mod menus;
pub mod modal;
pub mod opening;
pub mod options;
pub mod os_window;
pub mod palettes;
pub mod parametric;
pub mod paste_special;
pub mod plotstyles;
pub mod quick;
pub mod save_changed;
pub mod save_loss;
pub mod saveas;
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
    /// The width of the floating command line in points; `None`: it follows the drawing area's.
    pub cmdline_width: Option<f32>,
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
    /// drawing, an opened one too; the Save As dialog starts from it. Save (QSAVE) of an opened
    /// file keeps that file's version.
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
    /// The interface as a first start shows it: every panel and bar on, the default save format and version.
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
            cmdline_width: None,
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
    /// Bring the pending file dialog to the front when a second request is refused.
    pub raise_pick: Option<Box<dyn Fn()>>,
    /// Pick a `.lsp` file for APPLOAD, starting in the given folder (empty for the default one).
    /// `None` where there is no native file dialog: the desktop without one asks for the name,
    /// and the web (no file system) says to drop the file (`no_file_system`).
    pub pick_lisp: Option<Box<dyn Fn(&str) -> Option<String>>>,
    /// Pick a raster image file for IMAGEATTACH ([`Pick::Image`]). `None` where there is no
    /// native file dialog: IMAGEATTACH then asks for the file name at the command line.
    pub pick_image: Option<Box<dyn Fn() -> Option<String>>>,
    /// The host has no file system to read a path from (the browser): a dropped file's contents
    /// are what it loads, and APPLOAD says so instead of asking for a name it cannot read.
    pub no_file_system: bool,
    /// Choose a file to read: (file type description, extensions without the dot). Options ▸
    /// Profiles ▸ Import... shows only with one.
    pub pick_file: Option<Box<dyn Fn(&str, &[&str]) -> Option<String>>>,
    /// Choose a file to write: (suggested name, file type description, extensions). Options ▸
    /// Profiles ▸ Export... shows only with one.
    pub pick_save_file: Option<Box<dyn Fn(&str, &str, &[&str]) -> Option<String>>>,
    /// Pick a `.pgp` alias file, starting in the folder given (the last import's).
    pub pick_pgp: Option<Box<dyn Fn(Option<&str>) -> Option<String>>>,
    /// Show a folder in the system's file manager, creating it first if needed. `None` where
    /// there is no file manager to open (the web).
    pub open_folder: Option<Box<dyn Fn(&str) -> Result<(), Box<dyn std::error::Error>>>>,
    /// The picture on the system clipboard, also when there is text beside it (a paste of text
    /// comes without it). `None` where only the browser's own paste gives one.
    pub clipboard_picture: Option<Box<dyn Fn() -> Option<Result<egui::ColorImage, clipboard::TooLarge>>>>,
    /// The app binary's last step as the app leaves, run once at the end of its `on_exit`. On
    /// macOS every quit ends the process inside AppKit's terminate, after `on_exit`, so code
    /// after `eframe::run_native` never runs there (the Nightly session record is finished here).
    pub at_exit: Option<AtExitFn>,
}

/// Runs once when the app leaves ([`Services::at_exit`]).
pub type AtExitFn = Box<dyn FnOnce()>;

/// The file dialog to show: Open, PDFIMPORT's PDF picker, Save with the suggested file name,
/// APPLOAD's `.lsp` picker or ALIASEDIT's `.pgp` picker, starting in the given folder (empty
/// for the default one), IMAGEATTACH's raster image picker, or a profile file to import or (with
/// the suggested name) export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Open,
    Pdf,
    Save(String),
    /// A name for the single format already chosen in Save As.
    SaveAs(String),
    PlotStyleOpen,
    PlotStyleSave(String),
    Lisp(String),
    Pgp(String),
    Image,
    ProfileOpen,
    ProfileSave(String),
}

/// Shows a file dialog without waiting for it and calls the callback (from any thread) with the
/// chosen path, or `None` when the dialog is cancelled ([`Services::start_pick`]).
pub type StartPick = Box<dyn Fn(Pick, Box<dyn FnOnce(Option<String>) + Send>)>;

/// What to do with the path a file dialog chose ([`CadApp::pick_then`]).
type PickDone = Box<dyn FnOnce(&mut CadApp, String) -> Result<Value, String>>;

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
    /// The session's count of commands when the dialog opened.
    started: u64,
    then: PickDone,
    /// Run when the dialog is cancelled or cannot be shown, or when `then` fails.
    not_done: Option<Box<dyn FnOnce(&mut CadApp)>>,
}

/// The LISP files a launch named, until they are loaded ([`CadApp::open_lisp_files_after_reads`]).
#[derive(Default)]
struct LaunchLisp {
    files: Vec<std::path::PathBuf>,
    /// The drawings that were being read when the files were queued, in launch order: the ones
    /// the files were named with. Empty when nothing was being read, and the files load into the
    /// active drawing.
    drawings: Vec<std::path::PathBuf>,
    /// The uid of the drawing the first file was tried in: files left queued load there too.
    /// `None` until then.
    target: Option<u64>,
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
    /// The last command reported for each reserved Restore Interface chord, kept across history trimming.
    last_restore_shortcut_notices: Vec<(egui::KeyboardShortcut, String)>,
    /// The interface's own preferences from the Options dialog ([`options`]).
    pub options: options::UiOptions,
    /// The named profiles (Options ▸ Profiles, `options.profile`).
    pub profiles: options::Profiles,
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
    /// Bumped each time PLOT opens its dialog, so it starts again from the page setup.
    pub(crate) plot_generation: u32,
    /// Bumped each time a preview starts, so the window renders the drawing as it is now.
    pub(crate) preview_generation: u32,
    /// Drawings being read on worker threads ([`opening`]).
    pub opening: opening::Opening,
    /// The Save As dialog's choices while it is open ([`saveas`]).
    pub saveas: Option<saveas::SaveAsState>,
    /// LISP files named at launch that wait for the drawings being read ([`Self::open_lisp_files_after_reads`]).
    launch_lisp: LaunchLisp,
    link: link_open::State,
    /// The blank drawing standing in for files being read at launch ([`Self::mark_stand_in`]).
    stand_in: Option<stand_in::StandIn>,
    pub integrated_titlebar: bool,
    /// Both frames of Use system title bar, where it applies ([`title_bar::TitleBar`]).
    title_bar: Option<title_bar::TitleBar>,
    control_rx: Option<Receiver<ControlRequest>>,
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
    framework_host: std::sync::Arc<craft::host::Host>,
    /// The framework dialogs CADCraft keeps open (the update dialogs), run after its own UI.
    pub framework_dialogs: craft::ui::dialog::DialogHost,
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
    /// Close the open dialog as its title bar's × does ([`dialogs::show`]).
    pub(crate) close_dialog: dialogs::Close,
    /// Whether Options shows its Drawing Window Colors window.
    pub(crate) window_colors_open: bool,
    /// The drawing UID and refusal shown by the Layer Properties Manager's delete alert.
    layer_delete_refusal: Option<(u64, String)>,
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
    /// A template with several layouts, waiting for which to add ([`layout_template`]).
    pub layout_template: Option<layout_template::State>,
    /// The Paste Special window, with what the clipboard held when it opened ([`paste_special`]).
    pub(crate) paste_special: Option<paste_special::State>,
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
    /// The Leader Settings dialog's draft while QLEADER waits on it ([`qleaderdlg`]).
    pub qleader_dlg: Option<qleaderdlg::QLeaderDlgState>,
    /// The Command Aliases dialog while open ([`aliasdlg`]).
    pub alias_dlg: Option<aliasdlg::AliasDlgState>,
    /// The Hatch and Gradient dialog while open or picking ([`hatchdlg`]).
    pub hatch_dlg: Option<hatchdlg::HatchDlgState>,
    rename_dlg: Option<renamedlg::State>,
    /// The Array dialog while open or picking ([`arraydlg`]).
    pub array_dlg: Option<arraydlg::ArrayDlgState>,
    /// The Adjust Image window was asked for and its command still runs ([`imagedlg`]).
    pub image_dlg: bool,
    /// Which command (`Session::last_command_number`) last asked for that window.
    pub image_dlg_started: Option<u64>,
    /// The Browse Layers window while open ([`laywalkdlg`]).
    pub lay_walk: Option<laywalkdlg::State>,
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
    /// The Attribute Definition dialog ([`attdefdlg`]).
    pub attdef: attdefdlg::State,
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
        session.save_origin = cadcraft_engine::Origin::Person;
        session.no_file_system = services.no_file_system;
        CadApp {
            system_languages: Vec::new(),
            system_animations: None,
            system_cursor_default: false,
            native_menus: cfg!(target_os = "macos"),
            alt_tap: menus::AltTap::default(),
            session,
            ui: UiState::default(),
            last_restore_shortcut_notices: Vec::new(),
            options: options::UiOptions::default(),
            profiles: options::Profiles::default(),
            services,
            file_providers: file_providers::Host::default(),
            canvas: canvas::CanvasState::default(),
            spacemouse: spacemouse::State::default(),
            quickcalc: palettes::quickcalc::State::default(),
            cmd: cmdline::CmdLine::default(),
            status: None,
            open_error: None,
            plot_generation: 0,
            preview_generation: 0,
            opening: opening::Opening::default(),
            saveas: None,
            launch_lisp: LaunchLisp::default(),
            link: link_open::State::default(),
            stand_in: None,
            integrated_titlebar: false,
            title_bar: None,
            control_rx: None,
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
            framework_dialogs: craft::ui::dialog::DialogHost::default(),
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
            close_dialog: dialogs::Close::No,
            window_colors_open: false,
            layer_delete_refusal: None,
            quit_confirmed: false,
            closing: None,
            save_loss: None,
            save_loss_accepted: None,
            save_changed: None,
            layout_template: None,
            paste_special: None,
            autosave: None,
            recovery: autosave::Recovery::default(),
            gpu_faults: std::sync::Arc::default(),
            gpu_notice: None,
            fault: fault::UiFault::default(),
            autosave_notice: None,
            qleader_dlg: None,
            alias_dlg: None,
            hatch_dlg: None,
            rename_dlg: None,
            array_dlg: None,
            image_dlg: false,
            image_dlg_started: None,
            lay_walk: None,
            attedit: attedit::State::default(),
            bedit: bedit::State::default(),
            wblock: wblock::State::default(),
            #[cfg(not(target_arch = "wasm32"))]
            updates_rt: updates_ui::Runtime::default(),
            pending_pick: None,
            attdef: attdefdlg::State::default(),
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
            Pick::Save(_) | Pick::SaveAs(_) => self.services.pick_save.is_some(),
            Pick::Lisp(_) => self.services.pick_lisp.is_some(),
            Pick::Pgp(_) => self.services.pick_pgp.is_some(),
            Pick::Image => self.services.pick_image.is_some(),
            Pick::ProfileOpen => self.services.pick_file.is_some(),
            Pick::ProfileSave(_) => self.services.pick_save_file.is_some(),
        };
        if !available {
            return None;
        }
        if self.pending_pick.is_some() {
            return Some(Err(self.refuse_second_pick()));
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
            self.pending_pick = Some(PendingPick { answer, doc, for_close: false, started: self.session.commands_started, then, not_done: None });
            return Some(Ok(Value::Null));
        }
        let path = match &pick {
            Pick::Open => self.services.pick_open.as_ref().and_then(|f| f()),
            Pick::PlotStyleOpen => self.services.pick_plot_style_open.as_ref().and_then(|f| f()),
            Pick::PlotStyleSave(name) => self.services.pick_plot_style_save.as_ref().and_then(|f| f(name)),
            Pick::Pdf => self.services.pick_pdf.as_ref().or(self.services.pick_open.as_ref()).and_then(|f| f()),
            Pick::Save(name) | Pick::SaveAs(name) => self.services.pick_save.as_ref().and_then(|f| f(name)),
            Pick::Lisp(dir) => self.services.pick_lisp.as_ref().and_then(|f| f(dir)),
            Pick::Pgp(dir) => self.services.pick_pgp.as_ref().and_then(|f| f(Some(dir.as_str()).filter(|d| !d.is_empty()))),
            Pick::Image => self.services.pick_image.as_ref().and_then(|f| f()),
            Pick::ProfileOpen => self.services.pick_file.as_ref().and_then(|f| f(crate::tl!("CADCraft profile"), &["json"])),
            Pick::ProfileSave(name) => self.services.pick_save_file.as_ref().and_then(|f| f(name, crate::tl!("CADCraft profile"), &["json"])),
        };
        // The person at the window answered the dialog, whoever asked for it.
        self.opening.unattended = false;
        Some(match path {
            Some(path) => then(self, path),
            None => Ok(Value::Null),
        })
    }

    fn refuse_second_pick(&mut self) -> String {
        if let Some(raise) = &self.services.raise_pick {
            raise();
        }
        self.refuse_pick("A file dialog is already open; answer it first.".into())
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
            Ok(None) => self.drop_pick(),
            // The host dropped the answer without giving one: the dialog never opened (its
            // thread could not start) or failed.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.drop_pick();
                self.set_status("The file dialog could not be shown.");
            }
            Ok(Some(path)) => {
                if let Some(PendingPick { doc, started, then, not_done, .. }) = self.pending_pick.take()
                    && let Err(e) = i18n::with_language(self.language(), || self.make_active(doc, started, &path).and_then(|()| then(self, path)))
                {
                    if let Some(not_done) = not_done {
                        not_done(self);
                    }
                    self.set_status(e);
                }
                ctx.request_repaint();
            }
        }
    }

    /// End the file dialog that gave no answer.
    fn drop_pick(&mut self) {
        if let Some(not_done) = self.pending_pick.take().and_then(|p| p.not_done) {
            not_done(self);
        }
    }

    /// Make the drawing `uid` active again for the answer `path` of a dialog it asked for, or
    /// refuse when it was closed meanwhile, or when a command started since (after `started`
    /// commands) runs in another drawing: the switch would cancel it.
    fn make_active(&mut self, uid: Option<u64>, started: u64, path: &str) -> Result<(), String> {
        let Some(uid) = uid else { return Ok(()) };
        let Some(i) = self.session.docs.iter().position(|d| d.uid == uid) else {
            return Err(format!("The drawing was closed before the file dialog answered; nothing was done with {path}."));
        };
        if self.session.active != i {
            if self.session.prompting() && self.session.commands_started != started {
                return Err(crate::tf!(
                    "Another command started in another drawing while the file dialog was open; nothing was done with {path}.",
                    path = path
                )
                .to_string());
            }
            self.run("document.switch", json!({ "index": i }))?;
        }
        Ok(())
    }

    /// The interface language shown. Auto skips Japanese if its font is unavailable. A chosen
    /// language that needs a missing font, or whose catalog this build does not have yet (Dutch,
    /// European Portuguese), displays English.
    pub fn language(&self) -> &'static str {
        let l = self.ui.interface_language.resolve_with(&self.system_languages, |code| code != "ja" || theme::can_show(code));
        if i18n::has_catalog(l) && theme::can_show(l) { l } else { "en" }
    }

    /// Explain an English interface when Japanese was requested and could not be displayed.
    fn japanese_font_warning(&self) -> Option<&'static str> {
        (self.ui.interface_language.resolve(&self.system_languages) == "ja" && self.language() == "en").then_some(menus::NO_JAPANESE_FONT)
    }

    /// Report the language shown alongside the saved choice in interface state replies.
    fn report_interface_language(&self, report: &mut Value) {
        report["shownLanguage"] = json!(self.language());
        if let Some(warning) = self.japanese_font_warning() {
            report["languageWarning"] = json!(warning);
        }
    }

    /// Draw the canvas on the GPU with the app's wgpu render state (eframe's
    /// `CreationContext::wgpu_render_state`). Without it the canvas draws on the CPU. `stencil`:
    /// the format of the render pass's stencil buffer when the app asked for one (eframe
    /// `NativeOptions::stencil_buffer`); clipped viewports are clipped with it.
    pub fn set_wgpu(&mut self, rs: &egui_wgpu::RenderState, stencil: Option<egui_wgpu::wgpu::TextureFormat>) {
        self.canvas.gpu = Some(gpu::install(rs, &self.gpu_faults, stencil));
        self.canvas.gpu_device = Some(rs.device.clone());
        self.canvas.gpu_renderer = Some(rs.renderer.clone());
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
        // MENUBAR, TOOLBAR or RESTOREINTERFACE request applied at once.
        self.sync_bars();
        let r = self.session.execute(id, &params).map_err(|error| match &error {
            cadcraft_engine::EngineError::BadParams { cmd, msg } if cmd == "area" && msg == "Too many hatch islands to measure the filled area." => {
                crate::tl!("Too many hatch islands to measure the filled area.").to_owned()
            }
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
        layers::clear_inactive_delete_alert(self);
        if self.ui.start_tab && r.is_ok() && cadcraft_engine::cmd::find_command(id).is_some_and(|c| matches!(c.id, "open" | "recover")) {
            // Control opens do not go through the file picker or its completion handler.
            self.ui.start_tab = false;
        }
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

    /// Change interface state fields by name (`ui.set` and the Options dialog's All settings tab):
    /// `patch` is merged into [`UiState`]'s JSON and the result must still be a valid state, or
    /// nothing changes. Shortcuts reserved for Restore Interface are dropped, with the same
    /// command history notice as when loading preferences.
    pub fn set_ui_state(&mut self, patch: &serde_json::Map<String, Value>) -> Result<(), String> {
        let mut cur = serde_json::to_value(&self.ui).map_err(|e| e.to_string())?;
        if let Some(o) = cur.as_object_mut() {
            for (k, v) in patch {
                o.insert(k.clone(), v.clone());
            }
        }
        let mut u: UiState = serde_json::from_value(cur).map_err(|e| e.to_string())?;
        docking::validate(&u.docking).map_err(|e| e.to_string())?;
        if u.dialog != self.ui.dialog {
            self.window_colors_open &= options::shows_display(self.ui.dialog.as_deref()) && options::shows_display(u.dialog.as_deref());
        }
        u.shortcuts = keys::load(self, &serde_json::json!(u.shortcuts));
        self.ui = u;
        if patch.contains_key("interfaceLanguage") {
            menus::warn_if_language_font_missing(self);
        }
        // A patch can close the manager, or close and reopen it before a frame is drawn.
        layers::clear_inactive_delete_alert(self);
        Ok(())
    }

    /// Start a command as if typed (interactive when it has prompts).
    pub fn start(&mut self, name: &str) {
        self.start_or_error(name);
    }

    /// Start the command `name` the drawing's LISP defines, for the shortcut a user gave it. In a
    /// drawing that doesn't define it, nothing runs or is cancelled and the command line says why.
    /// `false` when the routine did not start.
    pub(crate) fn start_lisp(&mut self, name: &str) -> bool {
        // An expression still being worked out comes first: it can define the command, or drop it.
        self.session.lisp_settle_answer();
        if !self.session.defines_lisp_command(name) {
            self.session.echo(crate::tf!("{command} is not defined in this drawing. Load its LISP file first.", command = name.to_ascii_uppercase()));
            return false;
        }
        // As for any command started: a paste still waiting for the clipboard is dropped.
        if !self.paste.running {
            self.paste.cancel();
        }
        self.sync_bars();
        let started = self.session.start_lisp(name);
        if let Err(e) = &started {
            self.session.echo(e.to_string());
        }
        started.is_ok()
    }

    /// [`CadApp::start`], also returning the error echoed when the command is refused.
    fn start_or_error(&mut self, name: &str) -> Option<String> {
        // A LISP `c:` command beats the alias a dialog or clipboard route would take (also for a
        // repeated command: `last_command` can now be such an alias).
        // The app's own commands (ui.quit…) are not aliases: a routine of that name does not take them.
        let lower = name.to_ascii_lowercase();
        let own = app_owns_name(&lower);
        let lisp_wins = !own && self.session.lisp_command_beats_alias(name);
        if !lisp_wins && clipboard::defer(self, name, None) {
            return None;
        }
        // Starting another command drops a paste still waiting for the clipboard.
        if !self.paste.running {
            self.paste.cancel();
        }
        // The app's own names answer in any case here, as they do typed.
        let ui_name = if own { lower.as_str() } else { name };
        if !lisp_wins && menus::run_ui_command(self, ui_name, &Value::Null).is_some() {
            return None;
        }
        if unknown_app_name(&lower) {
            let error = cadcraft_engine::EngineError::UnknownCommand(name.to_string()).to_string();
            self.session.echo(error.clone());
            return Some(error);
        }
        self.sync_bars();
        let error = self.session.start(name).err()?.to_string();
        self.session.echo(error.clone());
        Some(error)
    }

    /// Run again what Repeat offers. A routine of the drawing goes to the engine as it is: one
    /// named like an app command (`c:ui.quit`, run as `_ui.quit`) must not reach the app's handler,
    /// and one named like a built-in command (run by its shortcut) must not start that command.
    pub(crate) fn repeat(&mut self, name: &str) {
        if self.session.repeat_routine() == Some(name) {
            self.start_lisp(name);
        } else if let Some(window) = self.repeat_with_window().map(str::to_string) {
            self.start(&window);
        } else {
            self.start(name);
        }
    }

    /// The command to repeat when repeating it opens a window or a file dialog again rather than
    /// asking at the command line: the array, Paste Special, Layer Walk and Adjust Image windows, and
    /// a drawing file picked for INSERT (its menu item) or XATTACH, which would ask for a block or file name
    /// to type. A routine of the drawing opens none.
    pub(crate) fn repeat_with_window(&self) -> Option<&str> {
        if self.session.repeat_routine().is_some() {
            return None;
        }
        let name = self.session.repeat_command()?;
        if name == "insert" && self.canvas.drawing_insert == Some(self.session.commands_started) {
            return Some(blocks_palette::INSERT_DRAWING);
        }
        let window = arraydlg::owns_repeat(name)
            || name == paste_special::COMMAND
            || name == laywalkdlg::DIALOG
            || (name == "imageadjust" && imagedlg::owns_repeat(self));
        (window || name == "xattach").then_some(name)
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
        // An Adjust Image window whose command has ended goes before this line can start another
        // one (Esc and `-IMAGEADJUST` arriving in the same frame): the new command has no window.
        imagedlg::resume(self);
        // Repeating the last command (empty line + Enter, or Space, which trims to empty) opens the
        // window of a command that has one (ARRAYRECT, ARRAYPOLAR, IMAGEADJUST, PASTESPEC); every other empty submit keeps
        // the engine's Enter repeat, so the Paste Table payload restore is untouched.
        if text.trim().is_empty()
            && !self.session.prompting()
            && let Some(name) = self.repeat_with_window().map(str::to_string)
        {
            return self.start_or_error(&name);
        }
        let mut unknown = None;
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
            // A command the drawing's LISP defines beats an alias of its name, here as in the engine:
            // the interface's dialogs and the clipboard must not take the alias first.
            let lisp_wins = !first.starts_with('\'') && !app_owns_name(&name.to_ascii_lowercase()) && self.session.lisp_command_beats_alias(&name);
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
            if !first.is_empty() && !lisp_wins && !json_form && !rename_with_inputs && menus::run_ui_command(self, &name, &Value::Null).is_some() {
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
            if !json_form && unknown_app_name(&name) {
                unknown = Some(cadcraft_engine::EngineError::UnknownCommand(first.to_string()));
            }
            // A bare PASTECLIP, PASTEBLOCK or PASTEORIG reads the system clipboard first.
            if text.trim() == first && !lisp_wins && clipboard::defer(self, &cadcraft_engine::cmd::resolve_alias(&name), Some(text)) {
                return None;
            }
        }
        let r = match unknown {
            Some(e) => Err(e),
            None => self.session.cmdline(text),
        };
        self.sync_bars();
        let e = match (r, fallback) {
            (Ok(()), _) => return None,
            (Err(cadcraft_engine::EngineError::UnknownCommand(_)), Some(f)) => return self.cmdline(f),
            (Err(e), _) => e.to_string(),
        };
        self.session.echo(e.clone());
        Some(e)
    }

    /// Apply a menu bar / tool bar change MENUBAR, TOOLBAR or RESTOREINTERFACE asked for, and report
    /// the bars shown.
    fn sync_bars(&mut self) {
        let b = std::mem::take(&mut self.session.bars_request);
        if b.restore {
            options::restore_layout(self);
        }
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

    /// Restore preferences saved by [`Self::prefs_json`]. Unknown or malformed values are ignored.
    /// For each reserved Restore Interface chord, the command history names the first command
    /// that would have kept it. Retries of the last reported binding for that chord are silent.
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
            self.ui.shortcuts = keys::load(self, keys);
        }
    }

    /// Whether the window may answer a request for the system clipboard (Edit > Paste) later than
    /// a couple of frames, as native Wayland does; elsewhere it never does ([`clipboard::Paste::set_late_answers`]).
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

    /// On a drawing, images start IMAGEATTACH and PDFs open Import PDF. On the Start page
    /// and for other file types, use [`Self::open_path`]. `others`: more files came in the same drop
    /// and are left out, even if the image is refused.
    #[cfg(not(target_arch = "wasm32"))]
    fn open_dropped(&mut self, ctx: &egui::Context, path: &Path, others: bool) {
        let pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let image = xrefs::is_image_file(path);
        if !(pdf || image) {
            return self.open_path(path);
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let refused = |why: String| {
            if others { tf!("{why} The other files were skipped.", why = why) } else { why }
        };
        let Some(text) = path.to_str() else {
            if image {
                return self.set_status(refused(tf!("{name} was not attached: its name is not valid Unicode.", name = name)));
            }
            return self.open_path(path);
        };
        // One window at a time: another dialog, a prompt such as "Save changes?", a file dialog,
        // a dialog the running command waits on, or the options of a PDF dropped just before, stays.
        let busy = self.ui.dialog.is_some() || self.shows_modal() || self.pending_pick.is_some() || canvas::command_dialog_up(self);
        if image && (busy || self.framework_dialogs.shows_modal() || mtext_editor::editing(self).is_some() || line_editor::editing(self).is_some()) {
            return self.set_status(refused(tf!("{name} was not attached: close the open window or text editor first.", name = name)));
        }
        // A waiting LISP routine would take the file name as its answer, or end with the command it
        // started.
        if image && self.session.lisp_running() {
            return self.set_status(refused(tf!("{name} was not attached: finish the current prompt first.", name = name)));
        }
        if busy {
            return self.set_status(tf!("{name} was not imported: close the open window first.", name = name));
        }
        if image {
            // As for any other command started: a paste still waiting for the clipboard is dropped.
            if !self.paste.running {
                self.paste.cancel();
            }
            let was_prompting = self.session.prompting();
            match xrefs::attach_image(self, text, was_prompting) {
                Err(why) => self.set_status(refused(why)),
                Ok(()) => {
                    ctx.memory_mut(|m| m.request_focus(framework::drawing_id()));
                    if !self.session.current_prompt().is_some_and(|p| p.accept.point) {
                        self.set_status(refused(tf!("{name} was not attached. Check the command history.", name = name)));
                    } else if others {
                        self.set_status(tf!("Only {name} is being attached. Drop the other files one at a time.", name = name));
                    }
                }
            }
        } else {
            exchange::import_pdf_window(self, text.to_string());
        }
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
        // Checked before anything else uses the path: a refused one is never opened, and on Windows
        // a network path is refused before its host is contacted.
        if let Err(e) = cadcraft_engine::file_access::check_read(path) {
            return self.open_failed(format!("open: {e}"));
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

    /// Load LISP files named at launch once the drawings named with them have been read. A routine
    /// lives in the drawing that was active when it was loaded, so with a read still running the
    /// files wait for [`Self::finish_opening`], which loads them into the first of those drawings
    /// (in launch order) that opened, switching to it when another is active. When none opened (the
    /// reads failed or were cancelled) the files are not loaded, and the command line says so:
    /// the stand-in or another drawing is not the one they were named with. With no read running
    /// they load at once into the active drawing. Files queued behind a waiting routine go into the
    /// drawing the first one was loaded in, and are not loaded once it is closed.
    pub fn open_lisp_files_after_reads(&mut self, files: impl IntoIterator<Item = std::path::PathBuf>) {
        self.launch_lisp.files.extend(files);
        if self.opening.busy() {
            self.launch_lisp.drawings = self.opening.paths();
        }
        self.load_pending_lisp();
    }

    /// Load the files [`Self::open_lisp_files_after_reads`] kept, unless a read is still running.
    /// A file leaves the queue when it is tried; while a routine runs (one of the files may wait
    /// for input) the rest stay queued, and the next [`Self::finish_opening`] goes on. They also
    /// stay queued while another drawing than their target is active with a command running, since
    /// switching back would end it, and while a running command puts off the target's startup files.
    fn load_pending_lisp(&mut self) {
        if self.opening.busy() || self.launch_lisp.files.is_empty() || self.session.lisp_running() {
            return;
        }
        let started = self.launch_lisp.target.is_some();
        if started || !self.launch_lisp.drawings.is_empty() {
            match self.select_launch_drawing() {
                Some(true) => {}
                // Another drawing is active and a command is running in it: the switch would end
                // that command. The files stay queued, and the next pass after it ends goes on.
                Some(false) => return,
                None => {
                    self.discard_launch_lisp(started);
                    return;
                }
            }
            // The drawing selected is the target from here on: its startup files may make another.
            self.launch_lisp.target = self.session.state().ok().map(|s| s.uid);
        }
        // The drawing's startup files come first, as they do before a routine of the first frame.
        self.session.lisp_tick();
        // With no launch drawing, the files go into the one the startup files leave active.
        if self.launch_lisp.target.is_none() {
            self.launch_lisp.target = self.session.state().ok().map(|s| s.uid);
        }
        // Startup files put off by a running command still come first: the queue waits with them.
        if self.launch_lisp.target.is_some_and(|uid| self.session.lisp_startup_pending(uid)) {
            return;
        }
        let mut first = !started && self.launch_lisp.drawings.is_empty();
        while !self.session.lisp_running() && !self.launch_lisp.files.is_empty() {
            // The startup files above, or a file as it loaded, may have switched or closed drawings:
            // every file but the very first of a launch without a drawing (whose target was just
            // taken) goes into the target again, waits while a command runs elsewhere, or is not
            // loaded once it is closed.
            if !first {
                match self.select_launch_drawing() {
                    Some(true) => {}
                    Some(false) => break,
                    None => {
                        self.discard_launch_lisp(true);
                        return;
                    }
                }
            }
            first = false;
            let f = self.launch_lisp.files.remove(0);
            // The person named it at launch: a frame that carries the agent folders (input an
            // agent queued is still waiting) does not hold its loading to them.
            cadcraft_engine::file_access::confine(None, || self.open_path(&f));
        }
        if self.launch_lisp.files.is_empty() {
            self.launch_lisp = LaunchLisp::default();
        }
    }

    /// Drop the queued launch files without loading them, and say so for each on the command line.
    /// `started`: the drawing the first file was tried in was closed, rather than a drawing named
    /// at launch not opening.
    fn discard_launch_lisp(&mut self, started: bool) {
        let why = if started { "the drawing the launch files started in was closed" } else { "the drawing it was named with did not open" };
        for f in std::mem::take(&mut self.launch_lisp).files {
            self.session.echo(format!("{}: not loaded, {why}", f.display()));
        }
    }

    /// Make the drawing the launch files go into the active one: the one the first of them was
    /// tried in, and before that the first drawing the launch named that is open. False when it is
    /// not open (it failed, was cancelled, or was closed since): `None`. `Some(false)` when another
    /// drawing is active and a command is running there, since the switch would end that command:
    /// the caller waits and tries again. A command left running in the target itself does not stop the switch.
    fn select_launch_drawing(&mut self) -> Option<bool> {
        let docs = &self.session.docs;
        let target = match self.launch_lisp.target {
            Some(uid) => docs.iter().position(|d| d.uid == uid),
            None => self
                .launch_lisp
                .drawings
                .iter()
                .find_map(|p| docs.iter().position(|d| d.path.as_deref().is_some_and(|dp| opening::same_path(Path::new(dp), p)))),
        };
        let index = target?;
        if self.session.state().is_ok_and(|s| s.uid == docs[index].uid) {
            return Some(true);
        }
        if self.session.running.is_some() {
            return Some(false);
        }
        self.run("document.switch", json!({"index": index})).is_ok().then_some(true)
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
    /// OPEN is reported. Called every frame. Once no read is left, it loads the LISP files that
    /// waited for them ([`Self::open_lisp_files_after_reads`]).
    pub fn finish_opening(&mut self) {
        for opening::Finished { path, outcome, unattended, roots } in self.opening.poll() {
            self.opening.unattended = unattended;
            // Asked before anything below changes what is active.
            let spare = self.unused_stand_in(&path);
            // A drawing may have been opened or saved at this path while the read was pending.
            if self.select_open_drawing(&path) {
                if let Some(uid) = spare {
                    self.close_stand_in(uid);
                }
                // The user's own read can fail after an agent's opened the drawing (the file was
                // deleted in between): the drawing stays, and the user is still told.
                if let (false, Err(e)) = (unattended, outcome) {
                    self.open_failed(e);
                }
                link_open::finished(self, &path);
                continue;
            }
            // A recent file that is gone can never be opened again: drop it from the list. A path
            // whose existence can't be checked (a folder that denies access) stays.
            if outcome.is_err() && matches!(path.try_exists(), Ok(false)) {
                let path = path.to_string_lossy();
                self.ui.recent_files.retain(|p| *p != path);
            }
            let r = match outcome {
                // Its xrefs and images are read here, held to the folders the open was.
                Ok(f) => cadcraft_engine::file_access::confine(roots.as_ref(), || self.session.finish_open(f)).map_err(|e| e.to_string()),
                Err(e) => Err(e),
            };
            if let Err(e) = &r {
                self.session.echo(e.clone());
            }
            let read = r.is_ok();
            self.opened(r);
            // After `opened`, which finds the new drawing by its index.
            if let Some(uid) = spare.filter(|_| read) {
                self.close_stand_in(uid);
            }
            link_open::finished(self, &path);
        }
        self.opening.unattended = false;
        self.forget_stand_in_once_read();
        self.load_pending_lisp();
    }

    /// Cancel the drawings being read in the background (the Opening card's Cancel, or Esc with
    /// nothing else to cancel): nothing they read is added, the recent files stay as they are, and
    /// the command line and status bar say which open was cancelled. False when none was being read.
    pub fn cancel_opening(&mut self) -> bool {
        let cancelled = self.opening.cancel_all();
        let Some(first) = cancelled.first() else { return false };
        self.link.cancelled();
        self.forget_stand_in_once_read();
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
        // A refused file (no drawing open, a routine running, a syntax error) shows in the status
        // bar too: the Start page has no command line. Not through `open_failed`, which would also
        // report it to a page embedding the web app as a file that couldn't be opened.
        if let Err(e) = self.session.lisp_load(name, text, false) {
            let e = e.to_string();
            self.session.echo(e.clone());
            self.set_status(e);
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
        self.open_contents(name, bytes);
    }

    /// [`Self::open_bytes`] for a drawing whose file the host stores under `name` (on the web, the
    /// page embedding the app): that is the drawing's own file, so Save writes it again instead of
    /// asking for a name as for a drawing that has none, or that was imported from a PDF.
    pub fn open_host_bytes(&mut self, name: &str, bytes: &[u8]) {
        if let Some(i) = self.open_contents(name, bytes)
            && cadcraft_engine::cmd::file::keeps_file(name, bytes)
            && let Some(doc) = self.session.docs.get_mut(i)
        {
            doc.path = Some(name.to_string());
        }
    }

    /// Open a file from its contents; the index of the drawing it opened as, if it did.
    fn open_contents(&mut self, name: &str, bytes: &[u8]) -> Option<usize> {
        if let Some(e) = Self::open_size_error(name, bytes.len() as u64) {
            self.open_failed(e);
            return None;
        }
        if is_lisp_file(name) {
            self.load_lisp(name, &cadcraft_engine::cmd::file::decode_script(bytes));
            return None;
        }
        let data = cadcraft_engine::cmd::file::base64_encode(bytes);
        let r = self.run("open", json!({ "data": data, "name": name }));
        let index = r.as_ref().ok().and_then(|v| v.get("index")).and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
        self.opened(r);
        index
    }

    /// Report a file that could not be opened before OPEN ran (unreadable, too large) as a failed
    /// OPEN is reported: on the command line and as [`Self::open_error()`] does.
    pub fn open_failed(&mut self, e: impl Into<String>) {
        let e = e.into();
        self.session.echo(e.clone());
        self.open_error(e);
    }

    /// A drawing that could not be opened: logged, in the status bar, and in an alert that stays
    /// until dismissed ([`opening::failed_alert`], #2458).
    fn open_error(&mut self, e: String) {
        log::warn!("{e}");
        self.open_error = Some(e.clone());
        self.opening.note_failure(&e);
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
            Err(e) => self.open_error(e),
            Ok(v) => {
                // The latest open succeeded: an earlier failure nobody read yet is not its result.
                self.open_error = None;
                self.ui.start_tab = false;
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
        // A placement a control request finished: no click brings a frame for it.
        if i18n::with_language(self.language(), || placed::tick(self)) {
            ctx.request_repaint();
        }
        self.finish_opening();
        // Finishing an open switches to the new drawing.
        capture::note_identity(self, ctx);
        capture::drain(self, ctx);
        self.gpu_fault_tick(ctx);
        managers::plot_window_resume(self, ctx);
        managers::textstyle::forget_draft_of_other_drawing(self, ctx);
        hatchdlg::resume(self);
        imagedlg::resume(self);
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

    /// Whether a modal dialog is up: the "Save changes?" prompt, the lossy-save warning, the
    /// changed-file question, Layout from Template, Paste Special, Drawing Recovery or the alert for files that
    /// could not be opened. The
    /// floating panels' own OS windows take no input meanwhile (egui's `Modal` blocks only the
    /// main window). The app's other dialogs are ordinary windows that leave the drawing usable.
    pub fn shows_modal(&self) -> bool {
        self.close_prompt().is_some()
            || self.save_loss.is_some()
            || self.save_changed.is_some()
            || self.layout_template.is_some()
            || self.paste_special.is_some()
            || !self.recovery.items.is_empty()
            || self.opening.has_failures()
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

    /// Control commands and the input they queue have the same save policy, even when
    /// the client runs without folder restrictions and the input arrives a frame later.
    fn with_control_input<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> T {
        let origin = std::mem::replace(&mut self.session.save_origin, cadcraft_engine::Origin::Program);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(self)));
        self.session.save_origin = origin;
        match result {
            Ok(value) => value,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    /// Lay out the whole window. This is the only place with a real UI pass.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        if self.synthetic_injected {
            self.with_control_input(|app| app.ui_pass(ui));
        } else {
            self.ui_pass(ui);
        }
    }

    fn ui_pass(&mut self, ui: &mut egui::Ui) {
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
        if !craft::ui::runtime::frame::will_rerun(&ctx) {
            self.ui_frames = self.ui_frames.saturating_add(1);
            capture::issue(self, &ctx);
        }
    }

    /// Frame-only work, run from the first real UI pass (never from a hidden logic tick).
    fn ui_frame_begin(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        let language = self.language();
        if self.fonts_language.is_none()
            && let Some(warning) = self.japanese_font_warning()
        {
            // Keep any startup error in the status bar and explain the language in the history.
            if self.status.as_ref().is_some_and(|(message, _)| message != warning) {
                self.session.echo(warning.to_owned());
            } else {
                self.set_status(warning);
            }
        }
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
        canvas::note_scroll(self, ctx);
        menus::alt_shows_menu_bar(self, ctx);
        menus::shortcuts(self, ctx);
        self.zoom_keys(ctx, egui::ViewportId::ROOT);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
            let on_drawing = !self.session.docs.is_empty() && !self.ui.start_tab;
            let mut paths: Vec<&Path> = dropped.iter().map(|file| file.path()).filter(|path| !path.as_os_str().is_empty()).collect();
            // An image asks for its place on this drawing. Another file of the drop would end those
            // prompts, cover them with a window or show another drawing, so the first image goes alone.
            let image = paths.iter().copied().find(|path| on_drawing && xrefs::is_image_file(path));
            let others = image.is_some() && paths.len() > 1;
            if let Some(image) = image {
                paths = vec![image];
            }
            for path in paths {
                if on_drawing {
                    self.open_dropped(ctx, path, others);
                } else {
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
            opening::read_escape(self, ui.ctx());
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
        if self.session.docs.is_empty() {
            self.canvas.drawings_closed();
        }
        if has_doc && !self.ui.show_toolsets {
            palettes::toolsets_strip(self, ui);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
            if has_doc {
                docking::show(self, ui);
            } else {
                self.canvas.shown = None;
                chrome::start_page(self, ui);
            }
        });
        chrome::options_button(self, ui.ctx());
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
        link_open::show(self, ui.ctx());
        dialogs::show(self, ui.ctx());
        palettes::patterns::prompt_picker(self, ui.ctx());
        closing::prompt(self, ui);
        save_loss::prompt(self, ui);
        save_changed::prompt(self, ui);
        layout_template::prompt(self, ui.ctx());
        paste_special::prompt(self, ui.ctx());
        opening::failed_alert(self, ui.ctx());
        autosave::show(self, ui);
        autosave::gpu_notice(self, ui.ctx());
        autosave::failure_notice(self, ui.ctx());
        self.run_framework_dialogs(ui);
        // The click or key of this frame may have placed a picked drawing: the next one shows it.
        if placed::tick(self) {
            ui.ctx().request_repaint();
        }
        // Last, so the edges' resize cursors win over the drawing area's.
        window_edges::show(ui.ctx());
        self.had_keyboard = framework::widget_has_keyboard(ui.ctx());
        self.frame_ms = now_ms() - t0;
    }

    /// Drain each queued control request at most once (timed-out requests are skipped), dispatch it to `control::handle` or `capture::admit`, note the resulting capture identity and request a repaint.
    fn drain_control(&mut self, ctx: &egui::Context) {
        self.drain_agents(ctx);
        let Some(rx) = self.control_rx.take() else { return };
        while let Ok(req) = rx.try_recv() {
            // Timed out while queued: the client was told it did not run (#345).
            if !req.begin() {
                continue;
            }
            self.answer_control(ctx, &req, None);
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
            self.answer_control(ctx, &req, Some(&roots));
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn drain_agents(&mut self, _: &egui::Context) {}

    /// Run one control request, with `roots` in force while it runs, and send its reply (a
    /// screenshot's once captured).
    fn answer_control(
        &mut self,
        ctx: &egui::Context,
        req: &ControlRequest,
        roots: Option<&std::sync::Arc<cadcraft_engine::file_access::AutomationRoots>>,
    ) {
        let reply = req.reply.clone();
        match cadcraft_engine::file_access::confine(roots, || control::handle(self, ctx, req)) {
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

/// A name the app itself handles (`ui.*` commands and the few UI-only names without that prefix):
/// a routine of that name does not take it, as it does not take a built-in command's own name.
fn app_owns_name(lower: &str) -> bool {
    lower.starts_with("ui.") || lower == "textscr"
}

/// A `ui.` name no command has: it is still the app's, so the engine is not asked for a routine
/// of that name (`_ui.name` runs one).
fn unknown_app_name(lower: &str) -> bool {
    lower.starts_with("ui.") && cadcraft_engine::cmd::find_command(lower).is_none()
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
pub fn is_lisp_file(name: impl AsRef<Path>) -> bool {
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

    #[test]
    fn a_panicking_control_pass_returns_saves_to_the_person_at_the_window() {
        let mut a = app();
        a.guarded(&egui::Context::default(), |app| {
            app.with_control_input(|_| panic!("injected input failed"));
        });
        assert_eq!(a.fault.strikes, 1, "the window's panic guard still sees the failure");
        assert_eq!(a.session.save_origin, cadcraft_engine::Origin::Person);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn confined_frames_keep_the_windows_lock_alive_but_cannot_claim_another() {
        use cadcraft_engine::autosave::Autosaver;
        use cadcraft_engine::drawlock::{Locks, lock_path};
        use cadcraft_engine::file_access::AutomationRoots;
        use std::time::{Duration, SystemTime};

        let path = std::env::temp_dir().join(format!("cadcraft-heartbeat-{}.dxf", std::process::id()));
        let other = path.with_extension("dwg");
        let ctx = egui::Context::default();
        let mut a = app();
        a.session.new_drawing(false);
        a.session.state_mut().unwrap().path = Some(path.to_string_lossy().into_owned());
        a.autosave = Some(Autosaver::new("window").with_locks(Locks::with_heartbeat(Duration::ZERO)));
        a.guarded_logic(&ctx);
        let lock = lock_path(&path);
        let before = SystemTime::now() - Duration::from_secs(30);
        std::fs::OpenOptions::new().write(true).open(&lock).unwrap().set_modified(before).unwrap();

        a.session.new_drawing(false);
        a.session.state_mut().unwrap().path = Some(other.to_string_lossy().into_owned());
        a.agent_input_roots = Some(AutomationRoots::none());
        a.guarded_logic(&ctx);
        let refreshed = std::fs::metadata(&lock).unwrap().modified().unwrap();
        let claimed = lock_path(&other).exists();
        a.autosave.as_mut().unwrap().shutdown();
        assert!(refreshed > before, "the running window must keep its own lock fresh");
        assert!(!claimed, "agent input cannot take a new lock outside its folders");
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
        assert!(craft::ui::fonts::on_demand_registered(&ctx).is_empty(), "no on-demand font before drawing non-Latin text");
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
        let has_hangul = craft::ui::fonts::FontCandidates::files(&craft::ui::fonts::SystemCandidates, "Hang", None).into_iter().any(|p| p.is_file());
        if has_hangul {
            assert!(fonts_show(&mut a, &ctx, name), "the layer name shows its characters, not boxes");
            if needs_on_demand {
                assert!(!craft::ui::fonts::on_demand_registered(&ctx).is_empty(), "drawing the Hangul layer name registers an on-demand font");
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
        a.answer_control(&ctx, &req, None);
        assert!(a.agent_input_roots.is_none(), "--control input is not confined");
        a.synthetic.clear();
        let roots = cadcraft_engine::file_access::AutomationRoots::none();
        let (req, _reply) = control::ControlRequest::new("ui.text", json!({"text": "x"}));
        a.answer_control(&ctx, &req, Some(&roots));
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
        cadcraft_engine::file_access::confine(Some(&roots), || a.answer_control(&ctx, &req, None));
        assert_eq!(reply.wait(std::time::Duration::from_secs(5))["ok"], true);
        assert!(outside.is_file());
        let _ = std::fs::remove_file(outside);
    }

    /// A routine an agent starts through the agent link, in a frame whose `logic` began with no
    /// agent folders in force, writes nothing outside them in any later slice, the first one of the
    /// same `logic` call included.
    #[test]
    fn an_agents_routine_is_confined_from_the_same_frame_on() {
        use craft::automation::agents::{AgentLink, AgentSwitch, TOKEN_FILE};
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
            craft::automation::client::ControlClient::connect(([127, 0, 0, 1], port).into(), &token)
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

    /// A function an agent's request defines in a drawing it creates is not called by the app's
    /// startup step outside the agent folders. The file it names is in the temp folder, outside them.
    #[test]
    fn an_agents_startup_function_is_held_to_the_agent_folders() {
        use craft::automation::agents::{AgentLink, AgentSwitch, TOKEN_FILE};
        let dir = std::env::temp_dir().join(format!("cadcraft-lisp-startup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("agents");
        let support = dir.join("support");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&support).unwrap();
        let outside = dir.join("outside.txt");
        std::fs::write(&outside, "only-outside").unwrap();
        let mut a = app();
        a.session.set_lisp_support_dir(Some(support));
        a.session.new_drawing(false);
        let link = AgentLink::new(Some(dir.clone()), "CADCraft test");
        a.agents = agents::Agents::new(link, AgentSwitch::fixed(true, true), Some(dir.clone())).with_default_folder(Some(folder));
        let ctx = egui::Context::default();
        a.logic(&ctx);
        let port = a.agents.status().port.unwrap();
        let token = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap().trim().to_string();
        let path = outside.to_string_lossy().replace('\\', "/");
        let text = format!(
            "new\n(defun S::STARTUP () (setq f (open \"{path}\" \"r\")) (if f (progn (setq got (read-line f)) (close f))) (prompt \"agent-startup-done\"))\n"
        );
        let agent = std::thread::spawn(move || {
            craft::automation::client::ControlClient::connect(([127, 0, 0, 1], port).into(), &token)
                .map_err(|e| format!("{e:?}"))?
                .call("cmdline.script", json!({"text": text}))
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut after = 0;
        while after < 10 {
            assert!(std::time::Instant::now() < deadline, "the request never ended");
            a.logic(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
            if agent.is_finished() {
                after += 1;
            }
        }
        let reply = agent.join().expect("the agent thread");
        assert!(reply.is_ok(), "the window took the request: {reply:?}");
        assert_eq!(a.session.docs.len(), 2, "the script made a drawing: {:?}", a.session.log);
        let got = a.session.execute("lisp", &json!({"code": "got"})).unwrap();
        assert!(!got.to_string().contains("only-outside"), "read outside the agent folders: {got} {:?}", a.session.log);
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
        a.answer_control(&ctx, &req, Some(&roots));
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
