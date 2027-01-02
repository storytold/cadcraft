//! OPTIONS: the user's preferences, in one dialog and one JSON form.
//!
//! Typed (OPTIONS, OP), chosen from Tools ▸ Options… or, on macOS, CADCraft ▸ Settings… (⌘,),
//! OPTIONS opens the Options dialog ([`dialog`]). A JSON call never opens it: `options {}` reports
//! every preference and `options {"PICKBOX": 5, "modelBackground": "#ffffff"}` changes some (all
//! or nothing; `"reset": true` restores the defaults first). Upper-case names are the engine's
//! profile variables (`cadcraft_engine::cmd::options`); camel-case names are the interface's own:
//!
//! | name | value |
//! |---|---|
//! | `theme` | `"system"`, `"light"` or `"dark"` |
//! | `animations` | `"system"`, `"on"` or `"off"`: dialog and menu fades and smoothed scrolling |
//! | `interfaceLanguage` | `"auto"`, `"en"`, `"uk"`, `"pt-BR"`, `"de"`, `"es"`, `"cs"`, `"sk"`, `"ru"`, `"fr"`, `"zh"`, `"zh-TW"`, `"it"`, `"ko"`, `"sv"`, `"ar"`, `"he"`, `"hu"`, `"tr"`, `"bs"`, `"vi"`, `"el"`, `"ka"`, `"ta"`, `"nl"`, `"pt-PT"`, `"fi"`, `"bn"`, `"th"` or `"ja"` |
//! | `saveFormat` | `"dxf"` or `"dwg"`: the format Save As suggests for new drawings |
//! | `saveVersion` | `"2000"` … `"2018"`: the version drawings with no file yet are saved in |
//! | `SAVETIME` | minutes between automatic saves, 0–600 (0: off) |
//! | `SAVEFILEPATH` | the folder automatic saves go to |
//! | `ISAVEBAK` | 1: saving over a drawing keeps the previous file as `<name>.bak` (default); 0: no backup |
//! | `hoverDetails` | when the cursor rests on an object with no command running, a card beside it shows the object's main measurements and layer (default); `false`: no card |
//! | `trackpadZooms` | macOS: scrolling on a trackpad or a touch mouse zooms, and pans with ⇧ held; `false`: it pans (default). It does not change how turning a mouse wheel zooms |
//! | `timeSensitiveRightClick` | a quick right-click is Enter (between commands it runs what was typed, or repeats the last command) and holding the button opens the shortcut menu (default); `false`: `rightClickCommand` decides while a command runs, `rightClickDefault` and `rightClickEdit` between commands |
//! | `rightClickDuration` | how long the right button is held to open the menu while a command runs, 100–2000 ms (250) |
//! | `rightClickDefault`, `rightClickEdit` | with the time-sensitive right-click off, a right-click with no command running and nothing (`Default`) or something (`Edit`) selected: `"menu"` (the shortcut menu, default) or `"repeat"` (enters what was typed, or repeats the last command) |
//! | `rightClickCommand` | a right-click while a command runs, with the time-sensitive right-click off: `"menu"` (default), `"enter"`, or `"menuWithOptions"` (the menu when the prompt has options, else Enter) |
//! | `dockCommandLine` | the command line has a strip of its own below the drawing; `false`: it floats over the drawing (default) |
//! | `systemCursor` | keep the system cursor visible over the drawing area |
//! | `systemTitleBar` | where the desktop leaves the window frame to the app (GNOME on Wayland), keep the desktop's frame instead of the framework's title bar with the window buttons |
//! | `historyLines` | command-line history lines, 0–12 |
//! | `commandLineWidth` | the floating command line's width in points, 360–8192; `null`: it follows the drawing area's (default) |
//! | `modelBackground`, `paperBackground` | `"#rrggbb"`, or `null` for the default |
//! | `layoutBackground` | around the sheet on layout tabs: `"#rrggbb"`, or `null` for the default |
//! | `crosshairColor`, `gridMajorColor`, `gridMinorColor`, `autosnapColor`, `autotrackColor` | model space's crosshair, grid lines, AutoSnap marker and AutoTrack vector: `"#rrggbb"`, or `null` for the default |
//! | `selectionColor` | the colour selected objects are highlighted in: `"#rrggbb"`, or `null` for the theme's |
//! | `snapMarkerSize` | object snap marker size in points, 5–31 |
//! | `interfaceScale` | the interface's size, 0.5–3 (1: the system's own) |
//! | `dimStyle` | `{"DIMDEC": 2, "DIMDSEP": ","}`: dimension variables ([`DIM_OPTION_VARS`]) set on the current dimension style of the open drawing and kept for the drawings made from now on; reported as the current style's values |
//! | `dimDefaults` | the same kind of object, kept for new drawings only (`null` or `{}` forgets them) |
//! | `QNEWTEMPLATE` | the template file new drawings are made from (`""`: none) |
//! | `FONTALT` | the font that replaces a text style font that can't be found (`""`: the built-in one) |
//! | `FONTFALLBACK` | fonts searched for characters a text's font lacks, separated by commas |
//!
//! JSON replies include `shownLanguage` and, when Japanese falls back to English, `languageWarning`.
//! The read-only fields are ignored when a reply is submitted as an edit.
//!
//! SAVETIME, SAVEFILEPATH and ISAVEBAK are the engine's save settings, kept with the autosave state
//! rather than in the profile.
//!
//! The profile variables, the user's ALIASEDIT aliases and the interface preferences survive
//! restarts: the host saves [`CadApp::profile_json`] under [`PROFILE_KEY`] next to the interface
//! prefs and restores it with [`CadApp::load_profile`]. It also keeps the named
//! profiles ([`profiles`]: `options.profile`).

mod advanced;
mod dialog;
mod dimensions;
mod locations;
mod profiles;
mod profiles_tab;

pub use dialog::dialog;
pub(crate) use dialog::shows_display;
pub use profiles::{FIRST, MAX_PROFILES, Profiles};

use egui::Color32;
use serde_json::{Map, Value, json};

use cadcraft_engine::cmd::file::MAX_ALIAS_PROFILE_BYTES;

use crate::CadApp;
use crate::animation::AnimationPref;
use crate::theme::{self, ThemePref};

/// The host storage key for [`CadApp::profile_json`].
pub const PROFILE_KEY: &str = "cadcraft.profile";

/// The largest saved profile [`CadApp::load_profile`] reads: everything [`CadApp::profile_json`]
/// writes — a full ALIASEDIT alias set (up to [`MAX_ALIAS_PROFILE_BYTES`]), the named profiles (up
/// to [`profiles::MAX_SAVED_BYTES`]) and the profile variables, colours and interface preferences —
/// plus the JSON around them. A valid profile is never refused; anything larger is corrupt or
/// hostile.
pub const MAX_PROFILE_BYTES: usize = MAX_ALIAS_PROFILE_BYTES + profiles::MAX_SAVED_BYTES + PROFILE_OVERHEAD_BYTES;

/// Room for the profile variables, the interface preferences and the JSON around them.
const PROFILE_OVERHEAD_BYTES: usize = 64 * 1024;

/// The longest SAVEFILEPATH the JSON form accepts.
const MAX_PATH_CHARS: usize = 1024;

/// Object snap marker sizes the Options dialog offers, in points.
pub const SNAP_MARKER_SIZES: std::ops::RangeInclusive<f32> = 5.0..=31.0;

/// Interface scales the JSON form accepts (1: the system's own size).
pub const INTERFACE_SCALES: std::ops::RangeInclusive<f32> = 0.5..=3.0;

/// The drawing-area elements the Drawing Window Colors dialog (Options ▸ Display ▸ Colors...)
/// colours besides the model and paper backgrounds, by their JSON names.
pub const WINDOW_COLORS: [&str; 6] = ["layoutBackground", "crosshairColor", "gridMajorColor", "gridMinorColor", "autosnapColor", "autotrackColor"];

/// The dimension variables the Options dialog and the `dimStyle` / `dimDefaults` JSON keys edit:
/// units and precision, the decimal separator, zero suppression, rounding, prefix and suffix,
/// angular units, text and arrow sizes.
pub const DIM_OPTION_VARS: &[&str] = &[
    "DIMLUNIT", "DIMDEC", "DIMDSEP", "DIMZIN", "DIMRND", "DIMLFAC", "DIMPOST", "DIMAUNIT", "DIMADEC", "DIMAZIN", "DIMFRAC", "DIMTXT", "DIMGAP",
    "DIMTAD", "DIMASZ", "DIMEXO", "DIMEXE", "DIMSCALE",
];

/// A `dimStyle` / `dimDefaults` object, checked: only [`DIM_OPTION_VARS`] (any case), and values a
/// dimension style takes. `null` is an empty object.
fn dim_map(key: &str, v: &Value) -> Result<Map<String, Value>, String> {
    let obj = match v {
        Value::Null => return Ok(Map::new()),
        Value::Object(o) => o,
        _ => return Err(format!("{key} must be an object of dimension variables")),
    };
    let mut out = Map::new();
    for (name, value) in obj {
        let n = name.trim().to_ascii_uppercase();
        if !DIM_OPTION_VARS.contains(&n.as_str()) {
            return Err(format!("{key}: {name} is not a dimension option ({})", DIM_OPTION_VARS.join(", ")));
        }
        out.insert(n, value.clone());
    }
    let rejected = cadcraft_engine::doc::DimStyle::default().apply_fields(&out);
    if !rejected.is_empty() {
        return Err(format!("{key}: invalid value for {}", rejected.join(", ")));
    }
    Ok(out)
}

/// How long a right-click may be held before it opens the menu, in milliseconds.
pub const RIGHT_CLICK_DURATIONS: std::ops::RangeInclusive<u32> = 100..=2000;

/// What a right-click does with no command running (Right-Click Customization's Default and Edit
/// modes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdleClick {
    /// Repeat the last command.
    Repeat,
    /// The shortcut menu.
    #[default]
    Menu,
}

impl IdleClick {
    pub const ALL: [IdleClick; 2] = [IdleClick::Repeat, IdleClick::Menu];

    /// The JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            IdleClick::Repeat => "repeat",
            IdleClick::Menu => "menu",
        }
    }

    pub fn parse(s: &str) -> Option<IdleClick> {
        IdleClick::ALL.into_iter().find(|c| c.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

/// What a right-click does while a command runs with the time-sensitive right-click off
/// (Right-Click Customization's Command mode).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommandClick {
    /// Enter.
    Enter,
    /// The shortcut menu, always.
    #[default]
    Menu,
    /// The shortcut menu when the prompt has options, else Enter.
    MenuWithOptions,
}

impl CommandClick {
    pub const ALL: [CommandClick; 3] = [CommandClick::Enter, CommandClick::Menu, CommandClick::MenuWithOptions];

    /// The JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            CommandClick::Enter => "enter",
            CommandClick::Menu => "menu",
            CommandClick::MenuWithOptions => "menuWithOptions",
        }
    }

    pub fn parse(s: &str) -> Option<CommandClick> {
        CommandClick::ALL.into_iter().find(|c| c.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

/// The interface's own preferences (the drafting ones are engine settings).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiOptions {
    /// Model-space background; `None` keeps the theme's.
    pub model_background: Option<Color32>,
    /// The sheet colour on layout tabs; `None` is white.
    pub paper_background: Option<Color32>,
    /// Around the sheet on layout tabs; `None` keeps the theme's.
    pub layout_background: Option<Color32>,
    /// Model space's crosshair, grid lines, AutoSnap marker and AutoTrack vector; `None` keeps
    /// the theme's (the crosshair and grid follow the model background).
    pub crosshair_color: Option<Color32>,
    pub grid_major_color: Option<Color32>,
    pub grid_minor_color: Option<Color32>,
    pub autosnap_color: Option<Color32>,
    pub autotrack_color: Option<Color32>,
    /// Object snap marker size in points.
    pub snap_marker_size: f32,
    /// The selection highlight colour; `None` keeps the theme's.
    pub selection_color: Option<Color32>,
    /// A quick right-click is Enter and a held one opens the shortcut menu (AutoCAD's
    /// time-sensitive right-click). Between commands that Enter runs what was typed, or repeats
    /// the last command; with neither, the click opens the shortcut menu. Off:
    /// [`Self::right_click_command`] decides while a command runs, and [`Self::right_click_default`]
    /// and [`Self::right_click_edit`] between commands.
    pub time_sensitive_right_click: bool,
    /// How long the right button is held to open the menu while a command runs, in milliseconds.
    pub right_click_hold_ms: u32,
    /// A right-click with no command running and nothing selected (Default mode) or a selection
    /// (Edit mode), with the time-sensitive right-click off.
    pub right_click_default: IdleClick,
    pub right_click_edit: IdleClick,
    /// A right-click while a command runs, with the time-sensitive right-click off.
    pub right_click_command: CommandClick,
    /// The size of every menu, palette, dialog and the command line (1: the system's own).
    pub interface_scale: f32,
    /// Look for a newer release when the app starts and offer to install it (desktop). Off,
    /// only Help ▸ Check for Updates… looks.
    pub check_updates_at_start: bool,
    /// When the cursor rests on an object with no command running, show a card beside it with
    /// the object's main measurements and its layer.
    pub hover_details: bool,
    /// Scrolling on a trackpad or a touch mouse zooms, and pans with ⇧ held (macOS, the one
    /// system that tells them from a wheel). Off, it pans.
    pub trackpad_zooms: bool,
    /// The command line has a strip of its own below the drawing instead of floating over it.
    pub dock_command_line: bool,
}

impl Default for UiOptions {
    fn default() -> Self {
        UiOptions {
            model_background: None,
            paper_background: None,
            layout_background: None,
            crosshair_color: None,
            grid_major_color: None,
            grid_minor_color: None,
            autosnap_color: None,
            autotrack_color: None,
            snap_marker_size: theme::SNAP_MARKER,
            selection_color: None,
            time_sensitive_right_click: true,
            right_click_hold_ms: (crate::context_menu::HOLD_SECS * 1000.0) as u32,
            right_click_default: IdleClick::Menu,
            right_click_edit: IdleClick::Menu,
            right_click_command: CommandClick::Menu,
            interface_scale: 1.0,
            check_updates_at_start: true,
            hover_details: true,
            trackpad_zooms: false,
            dock_command_line: false,
        }
    }
}

impl UiOptions {
    /// What the drawing area paints with.
    pub fn canvas(&self) -> theme::Canvas {
        theme::Canvas {
            model: self.model_background,
            paper: self.paper_background,
            snap_marker: self.snap_marker_size,
            selection: self.selection_color,
            crosshair: self.crosshair_color,
            grid_major: self.grid_major_color,
            grid_minor: self.grid_minor_color,
            snap: self.autosnap_color,
            track: self.autotrack_color,
            layout_bg: self.layout_background,
        }
    }

    /// The drawing-area colour called `key` (`modelBackground`, `paperBackground` or one of
    /// [`WINDOW_COLORS`]); `None` for another name.
    pub fn color_mut(&mut self, key: &str) -> Option<&mut Option<Color32>> {
        Some(match key {
            "modelBackground" => &mut self.model_background,
            "paperBackground" => &mut self.paper_background,
            "layoutBackground" => &mut self.layout_background,
            "crosshairColor" => &mut self.crosshair_color,
            "gridMajorColor" => &mut self.grid_major_color,
            "gridMinorColor" => &mut self.grid_minor_color,
            "autosnapColor" => &mut self.autosnap_color,
            "autotrackColor" => &mut self.autotrack_color,
            _ => return None,
        })
    }

    /// The user's colour for the element called `key` ([`Self::color_mut`]); `None` keeps the
    /// default.
    pub fn color(&self, key: &str) -> Option<Color32> {
        let mut o = *self;
        o.color_mut(key).and_then(|c| *c)
    }
}

/// `"#rrggbb"`.
pub fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// Parse `"#rrggbb"` (the `#` is optional).
pub fn parse_hex(s: &str) -> Option<Color32> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| h.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok());
    Some(Color32::from_rgb(byte(0)?, byte(2)?, byte(4)?))
}

fn color_json(c: Option<Color32>) -> Value {
    c.map_or(Value::Null, |c| json!(hex(c)))
}

/// Open the dialog for a typed or menu-invoked OPTIONS; run the JSON form for a call with
/// parameters; `options.profile` manages the named profiles. `None` if `id` isn't one of them.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id == profiles::COMMAND {
        return Some(profiles::run(app, params));
    }
    if !matches!(id, "options" | "op" | "preferences") {
        return None;
    }
    if params.is_null() {
        app.window_colors_open &= shows_display(app.ui.dialog.as_deref());
        app.ui.dialog = Some("options".into());
        return Some(Ok(Value::Null));
    }
    Some(run_json(app, params))
}

/// The interface preferences a JSON call may set, parsed before anything changes.
#[derive(Default)]
struct UiChanges {
    theme: Option<ThemePref>,
    animations: Option<AnimationPref>,
    language: Option<crate::i18n::Preference>,
    save_format: Option<crate::SaveFormat>,
    system_cursor: Option<bool>,
    system_title_bar: Option<bool>,
    history_lines: Option<usize>,
    cmdline_width: Option<Option<f32>>,
    model_background: Option<Option<Color32>>,
    paper_background: Option<Option<Color32>>,
    /// [`WINDOW_COLORS`] by name.
    window_colors: Vec<(&'static str, Option<Color32>)>,
    selection_color: Option<Option<Color32>>,
    snap_marker_size: Option<f32>,
    save_version: Option<crate::SaveVersion>,
    savetime: Option<u32>,
    savefilepath: Option<String>,
    isavebak: Option<bool>,
    time_sensitive_right_click: Option<bool>,
    hover_details: Option<bool>,
    trackpad_zooms: Option<bool>,
    dock_command_line: Option<bool>,
    right_click_hold_ms: Option<u32>,
    right_click_default: Option<IdleClick>,
    right_click_edit: Option<IdleClick>,
    right_click_command: Option<CommandClick>,
    interface_scale: Option<f32>,
    dim_style: Option<Map<String, Value>>,
    dim_defaults: Option<Map<String, Value>>,
    font_alt: Option<String>,
    font_fallback: Option<String>,
    check_updates_at_start: Option<bool>,
}

/// A colour setting of the JSON form: `"#rrggbb"`, or null for the theme's own.
fn color_param(key: &str, v: &Value) -> Result<Option<Color32>, String> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) => parse_hex(s).map(Some).ok_or_else(|| format!("{key} must be \"#rrggbb\" or null")),
        _ => Err(format!("{key} must be \"#rrggbb\" or null")),
    }
}

/// Read one interface key of the OPTIONS JSON form into `c`: `Ok(true)` when it is one, `Ok(false)`
/// for a key that belongs to the engine, an error for a bad value.
fn parse_ui(key: &str, v: &Value, c: &mut UiChanges) -> Result<bool, String> {
    let text = || v.as_str().ok_or_else(|| format!("{key} must be text"));
    match key {
        "theme" => c.theme = Some(ThemePref::parse(text()?).ok_or("theme must be system, light or dark")?),
        "animations" => c.animations = Some(AnimationPref::parse(text()?).ok_or("animations must be system, on or off")?),
        "interfaceLanguage" => {
            c.language = Some(
                crate::i18n::Preference::parse(text()?).ok_or_else(|| format!("interfaceLanguage must be {}", crate::i18n::Preference::codes()))?,
            )
        }
        "saveFormat" => c.save_format = Some(crate::SaveFormat::parse(text()?).ok_or("saveFormat must be dxf or dwg")?),
        "systemCursor" => c.system_cursor = Some(v.as_bool().ok_or("systemCursor must be true or false")?),
        "systemTitleBar" => c.system_title_bar = Some(v.as_bool().ok_or("systemTitleBar must be true or false")?),
        "historyLines" => {
            let n = v.as_u64().filter(|n| *n <= crate::cmdline::MAX_LINES as u64).ok_or("historyLines must be a whole number from 0 to 12")?;
            c.history_lines = Some(n as usize);
        }
        "commandLineWidth" => {
            c.cmdline_width = Some(match v {
                Value::Null => None,
                _ => Some(
                    v.as_f64()
                        .map(|n| n as f32)
                        .filter(|n| crate::cmdline::BAR_WIDTHS.contains(n))
                        .ok_or("commandLineWidth must be from 360 to 8192, or null")?,
                ),
            });
        }
        "modelBackground" => c.model_background = Some(color_param(key, v)?),
        "paperBackground" => c.paper_background = Some(color_param(key, v)?),
        "selectionColor" => c.selection_color = Some(color_param(key, v)?),
        "snapMarkerSize" => {
            let n = v.as_f64().filter(|n| SNAP_MARKER_SIZES.contains(&(*n as f32)) && n.is_finite()).ok_or("snapMarkerSize must be from 5 to 31")?;
            c.snap_marker_size = Some(n as f32);
        }
        "interfaceScale" => {
            let n = v.as_f64().filter(|n| n.is_finite() && INTERFACE_SCALES.contains(&(*n as f32))).ok_or("interfaceScale must be from 0.5 to 3")?;
            c.interface_scale = Some(n as f32);
        }
        "saveVersion" => {
            let name = v.as_str().map_or_else(|| v.to_string(), str::to_string);
            c.save_version = Some(crate::SaveVersion::parse(name.trim()).ok_or("saveVersion must be 2000, 2004, 2007, 2010, 2013 or 2018")?);
        }
        "timeSensitiveRightClick" => c.time_sensitive_right_click = Some(v.as_bool().ok_or("timeSensitiveRightClick must be true or false")?),
        k if WINDOW_COLORS.contains(&k) => {
            if let Some(s) = v.as_str()
                && (s.len() != 7 || !s.starts_with('#'))
            {
                return Err(format!("{key} must be \"#rrggbb\" or null"));
            }
            let colour = color_param(key, v)?;
            c.window_colors.extend(WINDOW_COLORS.iter().find(|n| **n == k).map(|n| (*n, colour)));
        }
        "dimStyle" => c.dim_style = Some(dim_map(key, v)?),
        "dimDefaults" => c.dim_defaults = Some(dim_map(key, v)?),
        "dockCommandLine" => c.dock_command_line = Some(v.as_bool().ok_or("dockCommandLine must be true or false")?),
        "hoverDetails" => c.hover_details = Some(v.as_bool().ok_or("hoverDetails must be true or false")?),
        "trackpadZooms" => c.trackpad_zooms = Some(v.as_bool().ok_or("trackpadZooms must be true or false")?),
        "rightClickDuration" => {
            let (lo, hi) = (f64::from(*RIGHT_CLICK_DURATIONS.start()), f64::from(*RIGHT_CLICK_DURATIONS.end()));
            let n =
                v.as_f64().filter(|n| n.is_finite() && (lo..=hi).contains(n)).ok_or("rightClickDuration must be from 100 to 2000 milliseconds")?;
            c.right_click_hold_ms = Some(n.round() as u32);
        }
        "rightClickDefault" => c.right_click_default = Some(IdleClick::parse(text()?).ok_or("rightClickDefault must be menu or repeat")?),
        "rightClickEdit" => c.right_click_edit = Some(IdleClick::parse(text()?).ok_or("rightClickEdit must be menu or repeat")?),
        "rightClickCommand" => {
            c.right_click_command = Some(CommandClick::parse(text()?).ok_or("rightClickCommand must be menu, enter or menuWithOptions")?)
        }
        "checkUpdatesAtStart" => c.check_updates_at_start = Some(v.as_bool().ok_or("checkUpdatesAtStart must be true or false")?),
        k if k.eq_ignore_ascii_case("SAVETIME") => {
            let max = cadcraft_engine::autosave::MAX_SAVETIME;
            let n = v
                .as_f64()
                .filter(|n| n.is_finite() && (0.0..=f64::from(max)).contains(n))
                .ok_or_else(|| format!("SAVETIME must be from 0 to {max} minutes"))?;
            c.savetime = Some(n.round() as u32);
        }
        // The engine's own setting (OPTIONS keeps it in the profile); checked here as the other
        // file settings are, then passed on.
        k if k.eq_ignore_ascii_case("QNEWTEMPLATE") => {
            setting_text(key, v)?;
            return Ok(false);
        }
        k if k.eq_ignore_ascii_case("FONTALT") => c.font_alt = Some(setting_text(key, v)?),
        k if k.eq_ignore_ascii_case("FONTFALLBACK") => c.font_fallback = Some(setting_text(key, v)?),
        k if k.eq_ignore_ascii_case("SAVEFILEPATH") => {
            let p = v.as_str().map(str::trim).filter(|p| p.chars().count() <= MAX_PATH_CHARS && !p.chars().any(char::is_control));
            c.savefilepath = Some(p.ok_or("SAVEFILEPATH must be a folder path")?.to_string());
        }
        k if k.eq_ignore_ascii_case("ISAVEBAK") => {
            let on = v.as_bool().or_else(|| v.as_i64().filter(|n| matches!(n, 0 | 1)).map(|n| n == 1));
            c.isavebak = Some(on.ok_or("ISAVEBAK must be 0 or 1")?);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// A file path or font names: text of at most [`MAX_PATH_CHARS`] characters, no control characters.
fn setting_text(key: &str, v: &Value) -> Result<String, String> {
    v.as_str()
        .map(str::trim)
        .filter(|p| p.chars().count() <= MAX_PATH_CHARS && !p.chars().any(char::is_control))
        .map(str::to_string)
        .ok_or_else(|| format!("{} must be text of at most {MAX_PATH_CHARS} characters", key.to_ascii_uppercase()))
}

/// The interface preferences as the JSON form reports them.
fn ui_json(app: &CadApp) -> Map<String, Value> {
    let o = &app.options;
    let mut m = Map::new();
    m.insert("theme".into(), json!(app.ui.theme.as_str()));
    m.insert("animations".into(), json!(app.ui.animations.as_str()));
    m.insert("interfaceLanguage".into(), json!(app.ui.interface_language.code()));
    m.insert("saveFormat".into(), json!(app.ui.save_format.as_str()));
    m.insert("systemCursor".into(), json!(app.ui.system_cursor));
    m.insert("systemTitleBar".into(), json!(app.ui.system_title_bar));
    m.insert("historyLines".into(), json!(app.ui.history_lines));
    m.insert("commandLineWidth".into(), json!(app.ui.cmdline_width));
    m.insert("modelBackground".into(), color_json(o.model_background));
    m.insert("paperBackground".into(), color_json(o.paper_background));
    m.insert("selectionColor".into(), color_json(o.selection_color));
    for key in WINDOW_COLORS {
        m.insert(key.into(), color_json(o.color(key)));
    }
    m.insert("snapMarkerSize".into(), json!(o.snap_marker_size));
    m.insert("interfaceScale".into(), json!(o.interface_scale));
    m.insert("saveVersion".into(), json!(app.ui.save_version));
    m.insert("SAVETIME".into(), json!(cadcraft_engine::autosave::savetime()));
    m.insert("SAVEFILEPATH".into(), json!(cadcraft_engine::autosave::savefilepath()));
    m.insert("ISAVEBAK".into(), json!(i32::from(cadcraft_engine::autosave::isavebak())));
    m.insert("timeSensitiveRightClick".into(), json!(o.time_sensitive_right_click));
    m.insert("dimStyle".into(), Value::Object(current_dim_style(app)));
    m.insert("dimDefaults".into(), Value::Object(app.session.dim_defaults.clone()));
    m.insert("FONTALT".into(), json!(cadcraft_fonts::ttf::font_alt()));
    m.insert("FONTFALLBACK".into(), json!(cadcraft_fonts::ttf::fallback_fonts()));
    m.insert("hoverDetails".into(), json!(o.hover_details));
    m.insert("trackpadZooms".into(), json!(o.trackpad_zooms));
    m.insert("dockCommandLine".into(), json!(o.dock_command_line));
    m.insert("rightClickDuration".into(), json!(o.right_click_hold_ms));
    m.insert("rightClickDefault".into(), json!(o.right_click_default.as_str()));
    m.insert("rightClickEdit".into(), json!(o.right_click_edit.as_str()));
    m.insert("rightClickCommand".into(), json!(o.right_click_command.as_str()));
    m.insert("checkUpdatesAtStart".into(), json!(o.check_updates_at_start));
    m
}

/// The name of the open drawing's current dimension style.
pub fn current_dim_style_name(app: &CadApp) -> Option<String> {
    app.session.doc().ok().map(|d| d.header.str("DIMSTYLE", "Standard"))
}

/// [`DIM_OPTION_VARS`] as the open drawing's current dimension style has them (empty with no
/// drawing).
pub fn current_dim_style(app: &CadApp) -> Map<String, Value> {
    let Ok(d) = app.session.doc() else { return Map::new() };
    let Some(style) = d.dim_style(&d.header.str("DIMSTYLE", "Standard")) else { return Map::new() };
    let fields = serde_json::to_value(style).unwrap_or(Value::Null);
    cadcraft_engine::doc::DIMVARS
        .iter()
        .filter(|(var, _)| DIM_OPTION_VARS.contains(var))
        .filter_map(|(var, field)| fields.get(*field).map(|v| ((*var).to_string(), v.clone())))
        .collect()
}

/// Every preference: the interface's and the engine's profile variables.
pub fn report(app: &CadApp) -> Value {
    let mut m = ui_json(app);
    if let Value::Object(engine) = cadcraft_engine::cmd::options::profile(&app.session) {
        m.extend(engine);
    }
    Value::Object(m)
}

/// Read-only language fields in replies can come back with edits to the preferences.
fn is_language_report_key(key: &str) -> bool {
    matches!(key, "shownLanguage" | "languageWarning")
}

/// The OPTIONS JSON form: validate everything, then change it.
fn run_json(app: &mut CadApp, params: &Value) -> Result<Value, String> {
    let Some(obj) = params.as_object() else { return Err("options: expected an object".into()) };
    let mut ui = UiChanges::default();
    let mut engine = Map::new();
    for (k, v) in obj {
        if !is_language_report_key(k) && !parse_ui(k, v, &mut ui)? {
            engine.insert(k.clone(), v.clone());
        }
    }
    let reset = engine.get("reset").and_then(Value::as_bool) == Some(true);
    // The drawing's style before everything else: the drawing can refuse it (a bad value, or a
    // dimension outside REFEDIT's working set), and then nothing at all was applied. The engine
    // checks its part (and refuses unknown names) next; if it refuses, the drawing is put back as
    // it was, with its undo and redo steps and those of a waiting command or routine (not by
    // Undo: with UNDO Control None no step was recorded, and an undone step would stay on the
    // redo stack).
    let kept = match &ui.dim_style {
        Some(style) if !style.is_empty() => app.session.checkpoint(),
        _ => None,
    };
    let put_back = |app: &mut CadApp| {
        if let Some(kept) = kept {
            app.session.restore_checkpoint(kept);
        }
    };
    if let Some(style) = &ui.dim_style
        && let Err(e) = set_current_dim_style(app, style)
    {
        put_back(app);
        return Err(e);
    }
    if let Err(e) = app.session.execute("options", &Value::Object(engine)) {
        put_back(app);
        return Err(e.to_string());
    }
    if reset {
        reset_ui(app);
    }
    app.apply_file_settings(&ui);
    if let Some(t) = ui.theme {
        app.ui.theme = t;
    }
    if let Some(a) = ui.animations {
        app.ui.animations = a;
    }
    if let Some(l) = ui.language {
        app.ui.interface_language = l;
        crate::menus::warn_if_language_font_missing(app);
    }
    if let Some(f) = ui.save_format {
        app.ui.save_format = f;
    }
    if let Some(b) = ui.system_cursor {
        app.ui.system_cursor = b;
    }
    if let Some(b) = ui.system_title_bar {
        app.ui.system_title_bar = b;
    }
    if let Some(n) = ui.history_lines {
        app.ui.history_lines = n;
    }
    if let Some(w) = ui.cmdline_width {
        app.ui.cmdline_width = w;
    }
    if let Some(c) = ui.model_background {
        app.options.model_background = c;
    }
    if let Some(c) = ui.paper_background {
        app.options.paper_background = c;
    }
    if let Some(c) = ui.selection_color {
        app.options.selection_color = c;
    }
    apply_window_colors(&mut app.options, &ui);
    if let Some(n) = ui.snap_marker_size {
        app.options.snap_marker_size = n;
    }
    if let Some(n) = ui.interface_scale {
        app.options.interface_scale = n;
    }
    if let Some(v) = ui.save_version {
        app.ui.save_version = v.year().to_string();
    }
    if let Some(m) = ui.savetime {
        cadcraft_engine::autosave::set_savetime(m);
    }
    if let Some(p) = &ui.savefilepath {
        cadcraft_engine::autosave::set_savefilepath(p);
    }
    if let Some(b) = ui.isavebak {
        cadcraft_engine::autosave::set_isavebak(b);
    }
    if let Some(b) = ui.time_sensitive_right_click {
        app.options.time_sensitive_right_click = b;
    }
    if let Some(b) = ui.hover_details {
        app.options.hover_details = b;
    }
    if let Some(b) = ui.trackpad_zooms {
        app.options.trackpad_zooms = b;
    }
    if let Some(b) = ui.dock_command_line {
        app.options.dock_command_line = b;
    }
    apply_right_click(&mut app.options, &ui);
    if let Some(b) = ui.check_updates_at_start {
        app.options.check_updates_at_start = b;
    }
    // `dimDefaults` replaces the defaults for new drawings, then `dimStyle` is merged in.
    if let Some(defaults) = ui.dim_defaults {
        app.session.set_dim_defaults(defaults);
    }
    if let Some(style) = ui.dim_style {
        let mut defaults = app.session.dim_defaults.clone();
        defaults.extend(style);
        app.session.set_dim_defaults(defaults);
    }
    let mut report = report(app);
    app.report_interface_language(&mut report);
    Ok(report)
}

/// Set `style` on the open drawing's current dimension style: a value the drawing refuses is an
/// error, with the drawing possibly changed ([`run_json`] puts it back).
fn set_current_dim_style(app: &mut CadApp, style: &Map<String, Value>) -> Result<(), String> {
    if style.is_empty() {
        return Ok(());
    }
    if let Some(name) = current_dim_style_name(app) {
        let mut params = style.clone();
        params.insert("name".into(), json!(name));
        params.insert("current".into(), json!(true));
        let r = app.session.execute("dimstyle", &Value::Object(params)).map_err(|e| e.to_string())?;
        if let Some(ignored) = r.get("ignored").and_then(Value::as_array).filter(|a| !a.is_empty()) {
            let names: Vec<String> = ignored.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)).collect();
            return Err(format!("dimStyle: invalid value for {}", names.join(", ")));
        }
    }
    Ok(())
}

/// The Drawing Window Colors elements set in `c`, each `None` for its default.
fn apply_window_colors(o: &mut UiOptions, c: &UiChanges) {
    for (key, color) in &c.window_colors {
        if let Some(slot) = o.color_mut(key) {
            *slot = *color;
        }
    }
}

/// Right-Click Customization's settings (the time-sensitive switch aside) from `c`.
fn apply_right_click(o: &mut UiOptions, c: &UiChanges) {
    if let Some(ms) = c.right_click_hold_ms {
        o.right_click_hold_ms = ms;
    }
    if let Some(m) = c.right_click_default {
        o.right_click_default = m;
    }
    if let Some(m) = c.right_click_edit {
        o.right_click_edit = m;
    }
    if let Some(m) = c.right_click_command {
        o.right_click_command = m;
    }
}

/// The menu bar, bars and panels as a first start shows them; every other preference stays. Both
/// RESTOREINTERFACE and Reset to Defaults go through here.
pub(crate) fn restore_layout(app: &mut CadApp) {
    let d = crate::UiState::default();
    // The panel arrangement goes through the dock, which also sets the panels' visibility.
    // Resetting it has no way to fail.
    let _ = crate::docking::command(app, true, &Value::Null);
    let ui = &mut app.ui;
    ui.show_toolbar = d.show_toolbar;
    ui.show_file_tabs = d.show_file_tabs;
    ui.show_status_bar = d.show_status_bar;
    ui.show_command_line = d.show_command_line;
    // A width set by dragging is part of the arrangement, as the panels' sizes are.
    ui.cmdline_width = d.cmdline_width;
    ui.show_viewcube = d.show_viewcube;
    ui.show_layer_list = d.show_layer_list;
    ui.toolset_tab = d.toolset_tab;
    ui.collapsed_groups = d.collapsed_groups;
    ui.hidden_tools = d.hidden_tools;
    // Where the host has no native menu bar the in-window one is the only menu: it must be there
    // (#1240).
    ui.in_window_menu = !app.native_menus;
}

/// The interface preferences back to their defaults (the interface language stays).
fn reset_ui(app: &mut CadApp) {
    // Everything interface, back to its defaults: a hidden menu bar, tool bar, palettes or
    // panels and a rearranged panel layout come back — once the menu bar is hidden there may be
    // no other way to reach the toggles (#1240). The interface language stays; the open dialog,
    // the start tab, the recent files and the remembered folders are state, not preferences, and
    // stay too. The user's keyboard shortcuts are their own customisation, which Window > Reset
    // Palettes keeps as well: a reset meant to bring a bar back must not lose them.
    let (language, dialog, start_tab) = (app.ui.interface_language, app.ui.dialog.take(), app.ui.start_tab);
    let recent_files = std::mem::take(&mut app.ui.recent_files);
    let shortcuts = std::mem::take(&mut app.ui.shortcuts);
    let (last_lisp_dir, last_pgp_dir) = (app.ui.last_lisp_dir.take(), app.ui.last_pgp_dir.take());
    app.ui = crate::UiState {
        interface_language: language,
        dialog,
        start_tab,
        recent_files,
        shortcuts,
        last_lisp_dir,
        last_pgp_dir,
        ..Default::default()
    };
    restore_layout(app);
    reset_interface_settings(app);
}

/// Automatic saves and backups on, as they are at first. OPTIONS' own reset leaves them alone.
fn reset_safety() {
    cadcraft_engine::autosave::set_savetime(cadcraft_engine::autosave::DEFAULT_SAVETIME);
    cadcraft_engine::autosave::set_isavebak(true);
}

/// Every preference a profile holds back to its default. The bars, the panels and the rest of the
/// interface's state stay, and so does the folder for automatic saves, which the host chooses.
fn reset_preferences(app: &mut CadApp) {
    let before = app.session.settings.clone();
    cadcraft_engine::cmd::options::reset(&mut app.session);
    if app.session.settings != before {
        app.session.touch();
    }
    reset_safety();
    let d = crate::UiState::default();
    let ui = &mut app.ui;
    ui.theme = d.theme;
    ui.animations = d.animations;
    ui.save_format = d.save_format;
    ui.save_version = d.save_version;
    ui.system_title_bar = d.system_title_bar;
    ui.history_lines = d.history_lines;
    reset_interface_settings(app);
}

/// The interface's settings kept outside [`crate::UiState`], and the system cursor, back to their
/// defaults.
fn reset_interface_settings(app: &mut CadApp) {
    // The Dimensions and Files tabs' settings go back to theirs: no saved dimension defaults
    // for new drawings, no alternate or fallback font (the engine's reset clears the template).
    app.session.set_dim_defaults(Map::new());
    let none = || Some(String::new());
    app.apply_file_settings(&UiChanges { font_alt: none(), font_fallback: none(), ..UiChanges::default() });
    app.ui.system_cursor = app.system_cursor_default;
    app.options = UiOptions::default();
}

impl CadApp {
    /// The user profile kept across restarts, as JSON for the host's storage ([`PROFILE_KEY`]):
    /// the engine's profile variables, the user's aliases (ALIASEDIT, not drawing data) and the
    /// interface preferences the interface prefs ([`CadApp::prefs_json`]) and the desktop
    /// workspace file (panels, command line) do not already keep, the current profile's name and
    /// the other named profiles ([`profiles`]).
    pub fn profile_json(&self) -> String {
        let mut v = json!({
            "version": 1,
            "sysvars": cadcraft_engine::cmd::options::profile(&self.session),
            "aliases": cadcraft_engine::cmd::file::alias_profile(),
            "systemCursor": self.ui.system_cursor,
            "modelBackground": color_json(self.options.model_background),
            "paperBackground": color_json(self.options.paper_background),
            "selectionColor": color_json(self.options.selection_color),
            "snapMarkerSize": self.options.snap_marker_size,
            "timeSensitiveRightClick": self.options.time_sensitive_right_click,
            "hoverDetails": self.options.hover_details,
            "trackpadZooms": self.options.trackpad_zooms,
            "dockCommandLine": self.options.dock_command_line,
            "rightClickDuration": self.options.right_click_hold_ms,
            "rightClickDefault": self.options.right_click_default.as_str(),
            "rightClickEdit": self.options.right_click_edit.as_str(),
            "rightClickCommand": self.options.right_click_command.as_str(),
            "interfaceScale": self.options.interface_scale,
            "dimDefaults": self.session.dim_defaults,
            "FONTALT": cadcraft_fonts::ttf::font_alt(),
            "FONTFALLBACK": cadcraft_fonts::ttf::fallback_fonts(),
            "checkUpdatesAtStart": self.options.check_updates_at_start,
            "profileName": self.profiles.current,
            "profiles": self.profiles.saved_json(),
        });
        if let Some(m) = v.as_object_mut() {
            for key in WINDOW_COLORS {
                m.insert(key.into(), color_json(self.options.color(key)));
            }
        }
        v.to_string()
    }

    /// Restore a profile saved by [`Self::profile_json`]. Unknown, malformed or out-of-range
    /// entries are skipped; a profile from a newer version still restores what it can.
    pub fn load_profile(&mut self, json: &str) {
        if json.len() > MAX_PROFILE_BYTES {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(json) else { return };
        if let Some(vars) = v.get("sysvars") {
            cadcraft_engine::cmd::options::restore(&mut self.session, vars);
        }
        // A profile from before QNEWTEMPLATE was an engine setting kept it at the top level.
        let in_sysvars = v.get("sysvars").and_then(Value::as_object).is_some_and(|m| m.keys().any(|k| k.eq_ignore_ascii_case("QNEWTEMPLATE")));
        if !in_sysvars && let Some(t) = v.get("QNEWTEMPLATE").and_then(|t| setting_text("QNEWTEMPLATE", t).ok()) {
            cadcraft_engine::cmd::options::restore(&mut self.session, &json!({ "QNEWTEMPLATE": t }));
        }
        // The user's aliases (ALIASEDIT) are settings, not drawing data; a malformed section is
        // skipped by the engine without touching the aliases already in use.
        if let Some(aliases) = v.get("aliases") {
            cadcraft_engine::cmd::file::restore_aliases(aliases);
        }
        let mut c = UiChanges::default();
        for key in [
            "systemCursor",
            "modelBackground",
            "paperBackground",
            "selectionColor",
            "snapMarkerSize",
            "timeSensitiveRightClick",
            "hoverDetails",
            "trackpadZooms",
            "dockCommandLine",
            "rightClickDuration",
            "rightClickDefault",
            "rightClickEdit",
            "rightClickCommand",
            "interfaceScale",
            "dimDefaults",
            "FONTALT",
            "FONTFALLBACK",
            "checkUpdatesAtStart",
        ]
        .into_iter()
        .chain(WINDOW_COLORS)
        {
            if let Some(value) = v.get(key) {
                let _ = parse_ui(key, value, &mut c);
            }
        }
        // A saved `false` leaves the host's default (`set_system_cursor_default`) in place.
        if c.system_cursor == Some(true) {
            self.ui.system_cursor = true;
        }
        if let Some(bg) = c.model_background {
            self.options.model_background = bg;
        }
        if let Some(bg) = c.paper_background {
            self.options.paper_background = bg;
        }
        if let Some(sel) = c.selection_color {
            self.options.selection_color = sel;
        }
        for (key, colour) in &c.window_colors {
            if let Some(slot) = self.options.color_mut(key) {
                *slot = *colour;
            }
        }
        if let Some(n) = c.snap_marker_size {
            self.options.snap_marker_size = n;
        }
        if let Some(b) = c.time_sensitive_right_click {
            self.options.time_sensitive_right_click = b;
        }
        if let Some(b) = c.hover_details {
            self.options.hover_details = b;
        }
        if let Some(b) = c.trackpad_zooms {
            self.options.trackpad_zooms = b;
        }
        if let Some(b) = c.dock_command_line {
            self.options.dock_command_line = b;
        }
        apply_right_click(&mut self.options, &c);
        if let Some(n) = c.interface_scale {
            self.options.interface_scale = n;
        }
        if let Some(b) = c.check_updates_at_start {
            self.options.check_updates_at_start = b;
        }
        self.apply_file_settings(&c);
        if let Some(defaults) = c.dim_defaults {
            self.session.restore_dim_defaults(defaults);
        }
        self.profiles.load(&v);
    }

    /// The Files tab's settings (process-wide): the default template and the font substitutes. A
    /// font change redraws the text; a font setting that stays as it is does not.
    fn apply_file_settings(&mut self, c: &UiChanges) {
        let fonts = || (cadcraft_fonts::ttf::font_alt(), cadcraft_fonts::ttf::fallback_fonts());
        let before = fonts();
        if let Some(name) = &c.font_alt {
            cadcraft_fonts::ttf::set_font_alt(name);
        }
        if let Some(list) = &c.font_fallback {
            cadcraft_fonts::ttf::set_fallback_fonts(list);
        }
        if fonts() != before {
            self.session.touch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colours_round_trip_and_bad_ones_are_refused() {
        let c = Color32::from_rgb(0x12, 0xab, 0xff);
        assert_eq!(parse_hex(&hex(c)), Some(c));
        assert_eq!(parse_hex("FFFFFF"), Some(Color32::WHITE));
        for bad in ["#+f+0+0", "", "#fff", "#gggggg", "#12345678", "#ééé", "#1234567"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn idle_and_command_clicks_parse_their_names() {
        for c in IdleClick::ALL {
            assert_eq!(IdleClick::parse(c.as_str()), Some(c));
        }
        for c in CommandClick::ALL {
            assert_eq!(CommandClick::parse(c.as_str()), Some(c));
        }
        assert_eq!(IdleClick::parse("enter"), None);
        assert_eq!(CommandClick::parse("repeat"), None);
    }
}
