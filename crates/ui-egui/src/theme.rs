//! Design tokens. Colours were measured from the reference look (dark slate chrome, near-black
//! navy model space) and are CADCraft's own values; every widget reads them from here.
//!
//! Two palettes: [`Tokens::DARK`] (the original look) and [`Tokens::LIGHT`]. The interface theme
//! changes the chrome (title and tool bar, menus, palettes, tabs, command line, status bar,
//! dialogs); the drawing area keeps its model-space colours in both, as drawing colours are not
//! part of the interface theme. [`Tokens::get`] returns the palette of the theme in use, which
//! [`CadApp::logic`](crate::CadApp::logic) resolves once per frame from the user's [`ThemePref`].

use std::cell::Cell;

use egui::{Color32, FontFamily, FontId, Theme, Visuals};
use serde::{Deserialize, Serialize};

/// The interface theme the user chose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    /// Follow the operating system's light/dark appearance, live.
    System,
    Light,
    /// The default: CADCraft's original look.
    #[default]
    Dark,
}

/// The theme `System` uses when the OS (or browser) reports no appearance.
pub const SYSTEM_FALLBACK: Theme = Theme::Dark;

impl ThemePref {
    pub const ALL: [ThemePref; 3] = [ThemePref::System, ThemePref::Light, ThemePref::Dark];

    pub fn as_str(self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
        }
    }

    pub fn parse(s: &str) -> Option<ThemePref> {
        ThemePref::ALL.into_iter().find(|t| t.as_str().eq_ignore_ascii_case(s.trim()))
    }

    /// The theme to show, given what the OS reports (`ctx.system_theme()`).
    pub fn resolve(self, system: Option<Theme>) -> Theme {
        match self {
            ThemePref::System => system.unwrap_or(SYSTEM_FALLBACK),
            ThemePref::Light => Theme::Light,
            ThemePref::Dark => Theme::Dark,
        }
    }
}

thread_local! {
    /// The theme in use on the UI thread (set by [`set_active`] each frame).
    static ACTIVE: Cell<Theme> = const { Cell::new(Theme::Dark) };
}

/// The theme [`Tokens::get`] returns colours for.
pub fn active() -> Theme {
    ACTIVE.with(Cell::get)
}

pub fn set_active(theme: Theme) {
    ACTIVE.with(|a| a.set(theme));
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub chrome: Color32,
    pub chrome_dark: Color32,
    pub panel: Color32,
    pub tab_active: Color32,
    pub control: Color32,
    pub control_hover: Color32,
    pub border: Color32,
    pub canvas: Color32,
    pub grid_minor: Color32,
    pub grid_major: Color32,
    pub axis_x: Color32,
    pub axis_y: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub icon: Color32,
    pub icon_accent: Color32,
    pub icon_point: Color32,
    pub accent: Color32,
    pub selection: Color32,
    /// A selected annotative object at its other scales (SELECTIONANNODISPLAY): the selection
    /// colour, faded.
    pub selection_faded: Color32,
    pub hover: Color32,
    pub grip: Color32,
    pub grip_hot: Color32,
    /// Grips of dynamic block references (AutoCAD's GRIPDYNCOLOR).
    pub grip_dyn: Color32,
    pub snap: Color32,
    /// COMPARE: objects only in this drawing, only in the other one, and the areas of change.
    pub compare_this: Color32,
    pub compare_other: Color32,
    pub compare_area: Color32,
    pub window_stroke: Color32,
    pub crossing_stroke: Color32,
    pub cmd_bg: Color32,
    pub toggle_on: Color32,
    /// Text fields and other inset (extreme) backgrounds.
    pub field: Color32,
    /// Selected text and selected list rows.
    pub select_bg: Color32,
    /// Lines and labels drawn straight onto the drawing area (UCS icon, viewport label, rubber
    /// bands): they follow the model-space background, not the interface theme.
    pub canvas_ink: Color32,
    /// The command-line history lines behind the input bar.
    pub cmd_history: Color32,
    pub cmd_border: Color32,
    /// Command-line keywords (`[Undo/Close]`) and their hover background.
    pub cmd_keyword: Color32,
    pub cmd_keyword_hover: Color32,
    /// The command-line AutoComplete list: background and the highlighted first row.
    pub list_bg: Color32,
    pub list_row: Color32,
    /// Transient warnings (status bar messages).
    pub warn: Color32,
    /// The drawing-area crosshair cursor and its pick box.
    pub crosshair: Color32,
    /// The sheet of paper on a layout tab.
    pub paper: Color32,
}

impl Tokens {
    pub const DARK: Tokens = Tokens {
        chrome: Color32::from_rgb(0x3b, 0x44, 0x53),
        chrome_dark: Color32::from_rgb(0x31, 0x38, 0x44),
        panel: Color32::from_rgb(0x3c, 0x44, 0x52),
        tab_active: Color32::from_rgb(0x4e, 0x5a, 0x6e),
        control: Color32::from_rgb(0x50, 0x5a, 0x6d),
        control_hover: Color32::from_rgb(0x5c, 0x67, 0x7c),
        border: Color32::from_rgb(0x23, 0x29, 0x30),
        canvas: Color32::from_rgb(0x22, 0x28, 0x2f),
        grid_minor: Color32::from_rgb(0x29, 0x30, 0x3a),
        grid_major: Color32::from_rgb(0x31, 0x39, 0x45),
        axis_x: Color32::from_rgb(0x56, 0x28, 0x29),
        axis_y: Color32::from_rgb(0x28, 0x4a, 0x2e),
        text: Color32::from_rgb(0xd7, 0xdb, 0xe0),
        text_dim: Color32::from_rgb(0xa3, 0xaa, 0xb4),
        text_faint: Color32::from_rgb(0x87, 0x8d, 0x96),
        icon: Color32::from_rgb(0xcf, 0xd4, 0xdb),
        icon_accent: Color32::from_rgb(0x4f, 0xa3, 0xf7),
        icon_point: Color32::from_rgb(0xf0, 0x7a, 0x3a),
        accent: Color32::from_rgb(0x3d, 0x8b, 0xfd),
        selection: Color32::from_rgb(0x4a, 0x8f, 0xff),
        selection_faded: Color32::from_rgba_premultiplied(0x21, 0x40, 0x72, 0x73),
        hover: Color32::from_rgb(0x9c, 0xc6, 0xff),
        grip: Color32::from_rgb(0x2f, 0x6b, 0xff),
        grip_hot: Color32::from_rgb(0xff, 0x3b, 0x3b),
        grip_dyn: Color32::from_rgb(0x26, 0xc6, 0xe8),
        snap: Color32::from_rgb(0x2f, 0xd0, 0x62),
        compare_this: Color32::from_rgb(0x4c, 0xd9, 0x7b),
        compare_other: Color32::from_rgb(0xff, 0x5c, 0x5c),
        compare_area: Color32::from_rgb(0xff, 0xb4, 0x3c),
        window_stroke: Color32::from_rgb(0x6f, 0xa8, 0xff),
        crossing_stroke: Color32::from_rgb(0x7f, 0xe0, 0x7f),
        cmd_bg: Color32::from_rgba_premultiplied(0x34, 0x3c, 0x4a, 0xf0),
        toggle_on: Color32::from_rgb(0x3d, 0x8b, 0xfd),
        field: Color32::from_rgb(0x31, 0x38, 0x44),
        select_bg: Color32::from_rgb(0x3d, 0x8b, 0xfd),
        canvas_ink: Color32::from_rgb(0xa3, 0xaa, 0xb4),
        cmd_history: Color32::from_rgba_unmultiplied_const(0x2a, 0x30, 0x3a, 170),
        cmd_border: Color32::from_rgb(0x55, 0x5f, 0x70),
        cmd_keyword: Color32::from_rgb(0x8f, 0xc1, 0xff),
        cmd_keyword_hover: Color32::from_rgb(0x2f, 0x5e, 0xa8),
        list_bg: Color32::from_rgb(0x2b, 0x31, 0x3b),
        list_row: Color32::from_rgb(0x3a, 0x42, 0x50),
        warn: Color32::from_rgb(0xff, 0xd0, 0x80),
        crosshair: Color32::from_rgb(0xe8, 0xe8, 0xe8),
        paper: Color32::WHITE,
    };

    /// Light grey chrome with dark text. The drawing-area colours (canvas, grid, axes, selection,
    /// grips, snap markers, selection windows) are the same as [`Tokens::DARK`]'s.
    pub const LIGHT: Tokens = Tokens {
        chrome: Color32::from_rgb(0xe4, 0xe7, 0xeb),
        chrome_dark: Color32::from_rgb(0xd5, 0xd9, 0xdf),
        panel: Color32::from_rgb(0xee, 0xf0, 0xf3),
        tab_active: Color32::from_rgb(0xc8, 0xd3, 0xe2),
        control: Color32::from_rgb(0xdc, 0xe0, 0xe6),
        control_hover: Color32::from_rgb(0xcb, 0xd2, 0xdc),
        border: Color32::from_rgb(0xb3, 0xba, 0xc4),
        text: Color32::from_rgb(0x1d, 0x23, 0x2b),
        text_dim: Color32::from_rgb(0x47, 0x50, 0x5c),
        text_faint: Color32::from_rgb(0x62, 0x6a, 0x76),
        icon: Color32::from_rgb(0x34, 0x3c, 0x48),
        icon_accent: Color32::from_rgb(0x1b, 0x6f, 0xd6),
        icon_point: Color32::from_rgb(0xd3, 0x5a, 0x1c),
        accent: Color32::from_rgb(0x2f, 0x7c, 0xf6),
        cmd_bg: Color32::from_rgba_unmultiplied_const(0xf9, 0xfa, 0xfb, 0xf0),
        toggle_on: Color32::from_rgb(0x2f, 0x7c, 0xf6),
        field: Color32::from_rgb(0xff, 0xff, 0xff),
        select_bg: Color32::from_rgb(0xb6, 0xd3, 0xfb),
        cmd_history: Color32::from_rgba_unmultiplied_const(0xf0, 0xf2, 0xf5, 0xdc),
        cmd_border: Color32::from_rgb(0xa9, 0xb0, 0xba),
        cmd_keyword: Color32::from_rgb(0x15, 0x59, 0xc0),
        cmd_keyword_hover: Color32::from_rgb(0xcf, 0xe0, 0xfa),
        list_bg: Color32::from_rgb(0xfb, 0xfc, 0xfd),
        list_row: Color32::from_rgb(0xe3, 0xe8, 0xef),
        warn: Color32::from_rgb(0x8a, 0x53, 0x00),
        ..Tokens::DARK
    };

    /// The palette of `theme`.
    pub fn of(theme: Theme) -> Tokens {
        match theme {
            Theme::Dark => Tokens::DARK,
            Theme::Light => Tokens::LIGHT,
        }
    }

    /// The palette of the theme in use, with the user's drawing-area colours ([`set_canvas`]).
    pub fn get() -> Tokens {
        CANVAS.with(Cell::get).over(Tokens::of(active()))
    }

    /// These tokens with `bg` as the model-space background: the grid, axes, crosshair and the
    /// lines drawn on the drawing area are recomputed to stay visible on it.
    pub fn with_model_background(self, bg: Color32) -> Tokens {
        let light = luminance(bg) > 0.5;
        let ink = if light { Color32::BLACK } else { Color32::WHITE };
        Tokens {
            canvas: bg,
            grid_minor: mix(bg, ink, 0.05),
            grid_major: mix(bg, ink, 0.11),
            axis_x: mix(bg, Color32::from_rgb(0xd0, 0x30, 0x30), 0.3),
            axis_y: mix(bg, Color32::from_rgb(0x30, 0xb0, 0x40), 0.3),
            canvas_ink: if light { Color32::from_rgb(0x47, 0x50, 0x5c) } else { Tokens::DARK.canvas_ink },
            crosshair: crosshair_color(bg),
            ..self
        }
    }
}

/// The thin crosshair and pickbox contrast with the surface under their centre.
pub(crate) fn crosshair_color(background: Color32) -> Color32 {
    if luminance(background) > 0.5 { Color32::from_rgb(0x20, 0x20, 0x20) } else { Tokens::DARK.crosshair }
}

/// The user's drawing-area preferences (Options ▸ Display and Drafting); `None` keeps the theme's
/// colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canvas {
    pub model: Option<Color32>,
    pub paper: Option<Color32>,
    /// The side of an object snap marker, in points.
    pub snap_marker: f32,
    /// The colour selected objects are highlighted in.
    pub selection: Option<Color32>,
}

/// How opaque [`Tokens::selection_faded`] is next to the selection colour.
const SELECTION_FADE: f32 = 0.45;

/// The default object snap marker size.
pub const SNAP_MARKER: f32 = 11.0;

impl Default for Canvas {
    fn default() -> Self {
        Canvas { model: None, paper: None, snap_marker: SNAP_MARKER, selection: None }
    }
}

impl Canvas {
    fn over(self, t: Tokens) -> Tokens {
        let t = match self.model {
            Some(bg) => t.with_model_background(bg),
            None => t,
        };
        let (selection, selection_faded) = match self.selection {
            Some(c) => (c, c.gamma_multiply(SELECTION_FADE)),
            None => (t.selection, t.selection_faded),
        };
        Tokens { paper: self.paper.unwrap_or(t.paper), selection, selection_faded, ..t }
    }
}

thread_local! {
    /// The drawing-area preferences in use on the UI thread (set by [`set_canvas`] each frame).
    static CANVAS: Cell<Canvas> = Cell::new(Canvas::default());
}

pub fn set_canvas(c: Canvas) {
    CANVAS.with(|v| v.set(c));
}

/// Half the side of an object snap marker, in points.
pub fn snap_marker_half() -> f32 {
    CANVAS.with(Cell::get).snap_marker / 2.0
}

/// Relative luminance of `c` (0 black … 1 white).
pub fn luminance(c: Color32) -> f32 {
    (0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b())) / 255.0
}

/// `a` moved the fraction `f` towards `b`.
fn mix(a: Color32, b: Color32, f: f32) -> Color32 {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * f).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

pub fn small() -> FontId {
    FontId::new(11.5, FontFamily::Proportional)
}
pub fn body() -> FontId {
    FontId::new(12.5, FontFamily::Proportional)
}
pub fn mono() -> FontId {
    FontId::new(12.0, FontFamily::Monospace)
}

/// Load a system UI font at run time when one is installed (not bundled), else keep egui's
/// bundled bounded Latin/icon faces (`default_fonts` + `monochrome_emoji_fonts`, enabled in the
/// workspace manifest for native and web); then CJK fonts after the Latin ones, so Latin text
/// keeps its look, in every interface
/// language: file, layout and layer names can be Japanese or Chinese whatever the interface
/// shows (#513). In a Chinese interface (`language` "zh…") the Chinese font comes first, else a
/// Japanese one, so names take their own glyph forms; in an Arabic interface an installed
/// Arabic font follows, and in a Tamil one an installed Tamil font ([`tamil_font`]). The
/// embedded Georgian face loads in every language, so the language picker can show ქართული. A
/// font embedded from craft-fonts comes
/// last, for systems without any (and the web build, which has no system fonts). A Korean
/// interface adds a Hangul font only when the CJK font found doesn't cover Hangul
/// ([`korean_font`]).
pub fn install_fonts(ctx: &egui::Context, language: &str) {
    install_fonts_for(ctx, language, Scripts::NONE);
}

/// The fonts [`install_fonts`] installs for `language`.
fn language_fonts(language: &str) -> egui::FontDefinitions {
    #[cfg(test)]
    LANGUAGE_FONT_READS.with(|n| n.set(n.get() + 1));
    let mut fonts = egui::FontDefinitions::default();
    let mut added: Vec<(String, std::sync::Arc<egui::FontData>)> = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let chinese = language.starts_with("zh");
    #[cfg(not(target_arch = "wasm32"))]
    {
        for path in installed(system_ui_candidates()) {
            // A Vietnamese interface takes the first one with its letters.
            if language == "vi" && vietnamese_font() != Some(path.as_path()) {
                continue;
            }
            if let Some(bytes) = read_capped(&path, MAX_UI_FONT_BYTES) {
                fonts.font_data.insert("system-ui".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
                if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) {
                    f.insert(0, "system-ui".into());
                }
                // Keep Hack first in Monospace, then use the system face for glyphs Hack lacks.
                if let Some(f) = fonts.families.get_mut(&FontFamily::Monospace) {
                    let at = f.iter().position(|name| name == "Hack").map_or(0, |i| i + 1);
                    f.insert(at, "system-ui".into());
                }
                break;
            }
        }
        if !chinese && let Some(face) = installed_japanese_face() {
            added.push(("system-japanese".into(), std::sync::Arc::new(face_font_data(face))));
        }
        if let Some(bytes) = cjk_font().and_then(|p| read_capped(p, MAX_UI_FONT_BYTES)) {
            added.push(("system-cjk".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes))));
        }
        // العربية: an installed Arabic face after the Latin ones (egui's bundled faces carry no
        // Arabic glyphs), for the Arabic interface.
        if language == "ar"
            && let Some(bytes) = arabic_font().and_then(|p| read_capped(p, MAX_UI_FONT_BYTES))
        {
            added.push(("system-arabic".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes))));
        }
        // עברית: an installed Hebrew face after the Latin ones (egui's bundled faces carry no
        // Hebrew glyphs), loaded in every interface so the language picker can show עברית.
        if let Some(face) = hebrew_font() {
            let mut data = egui::FontData::from_owned(face.bytes.as_ref().clone());
            data.index = face.index;
            added.push(("system-hebrew".into(), std::sync::Arc::new(data)));
        }
        // தமிழ்: likewise an installed Tamil face, for the Tamil interface.
        if language == "ta"
            && let Some(bytes) = tamil_font().and_then(|p| read_capped(p, MAX_UI_FONT_BYTES))
        {
            added.push(("system-tamil".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes))));
        }
    }
    let embedded: Vec<_> = cadcraft_fonts::CRAFT_FONTS.iter().collect();
    added.extend(
        embedded_ui_faces(&embedded, language)
            .into_iter()
            .map(|f| (format!("craft-{}", f.stem()), std::sync::Arc::new(egui::FontData::from_static(f.bytes)))),
    );
    // Korean: Noto Sans CJK and most CJK fonts above already cover Hangul; else a Hangul font.
    if language == "ko"
        && !cjk_covers_hangul()
        && let Some(face) = korean_font()
    {
        added.push(("korean-ui".into(), std::sync::Arc::new(face_font_data(face))));
    }
    for (name, data) in added {
        fonts.font_data.insert(name.clone(), data);
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(f) = fonts.families.get_mut(&family) {
                f.push(name.clone());
            }
        }
    }
    // `default_fonts` supplies Ubuntu-Light (Proportional) and Hack (Monospace). Hack also
    // carries the modifier symbols (⇧) that proportional shortcut labels use; keep it as a
    // bounded late fallback when Ubuntu-Light lacks one. The monochrome emoji face (enabled by
    // `monochrome_emoji_fonts`) supplies ⌘ in both families.
    if fonts.font_data.contains_key("Hack")
        && let Some(f) = fonts.families.get_mut(&FontFamily::Proportional)
        && !f.iter().any(|name| name == "Hack")
    {
        f.push("Hack".into());
    }
    fonts
}

/// egui font data for `face`, with its collection index: without the index egui draws face 0,
/// which need not be the face the gate checked.
fn face_font_data(face: &cadcraft_fonts::ttf::Face) -> egui::FontData {
    let mut data = egui::FontData::from_owned(face.bytes.as_ref().clone());
    data.index = face.index;
    data
}

/// Scripts names the interface shows (drawings, layers, layouts, blocks) may need a font for
/// beyond the ones [`install_fonts`] loads for every language (a set). CJK isn't one: every
/// interface loads CJK faces already (#513).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Scripts(u8);

impl Scripts {
    pub const NONE: Scripts = Scripts(0);
    pub const HANGUL: Scripts = Scripts(1);
    pub const THAI: Scripts = Scripts(1 << 1);
    pub const DEVANAGARI: Scripts = Scripts(1 << 2);
    pub const ARABIC: Scripts = Scripts(1 << 3);
    pub const HEBREW: Scripts = Scripts(1 << 4);
    /// Each script with a character a font must have to show it.
    #[cfg(not(target_arch = "wasm32"))]
    const SAMPLES: [(Scripts, char); 5] =
        [(Scripts::HANGUL, '한'), (Scripts::THAI, 'ก'), (Scripts::DEVANAGARI, 'क'), (Scripts::ARABIC, 'ع'), (Scripts::HEBREW, 'א')];

    /// The script of `c`, if it is one of these.
    pub fn of_char(c: char) -> Scripts {
        match u32::from(c) {
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => Scripts::HEBREW,
            // The Arabic blocks only: not the intervening Syriac, Thaana, NKo, Samaritan or Mandaic blocks, and
            // not U+FEFF (the byte order mark, which can lead any name).
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFE => Scripts::ARABIC,
            0x0900..=0x097F | 0xA8E0..=0xA8FF => Scripts::DEVANAGARI,
            0x0E00..=0x0E7F => Scripts::THAI,
            0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => Scripts::HANGUL,
            _ => Scripts::NONE,
        }
    }

    /// The scripts of `text`'s characters.
    pub fn of(text: &str) -> Scripts {
        text.chars().fold(Scripts::NONE, |s, c| s | Scripts::of_char(c))
    }

    pub fn contains(self, other: Scripts) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn without(self, other: Scripts) -> Scripts {
        Scripts(self.0 & !other.0)
    }
}

impl std::ops::BitOr for Scripts {
    type Output = Scripts;
    fn bitor(self, rhs: Scripts) -> Scripts {
        Scripts(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Scripts {
    fn bitor_assign(&mut self, rhs: Scripts) {
        self.0 |= rhs.0;
    }
}

/// Faces read for names' scripts. They stay for the process, so showing a script again never
/// re-reads a file, and egui shares these `Arc`s on every install instead of copying the bytes.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct NameFonts {
    faces: Vec<std::sync::Arc<egui::FontData>>,
    /// The interface font `resolved` was worked out against: whether the UI font has a script
    /// depends on it, so a new one (another interface language) starts the answers over.
    primary: Option<std::sync::Arc<egui::FontData>>,
    /// Scripts looked for, with the face that shows them (`None`: the UI font has them).
    resolved: Vec<(Scripts, Option<usize>)>,
    /// Scripts no installed font showed, with the font table's [`cadcraft_fonts::ttf::generation`]
    /// when that was found out. They are looked for again once the table changes (the user changed
    /// the font folders), not on a timer.
    unfound: Vec<(Scripts, u64)>,
    /// Scripts being looked for off the UI thread.
    loading: Scripts,
}

#[cfg(not(target_arch = "wasm32"))]
fn same_primary(a: &Option<std::sync::Arc<egui::FontData>>, b: &Option<std::sync::Arc<egui::FontData>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl NameFonts {
    /// Forget the misses found out against an older font table, so they are searched again.
    fn drop_stale_unfound(&mut self, generation: u64) {
        self.unfound.retain(|(_, g)| *g == generation);
    }

    /// Forget what was worked out against another interface font.
    fn use_primary(&mut self, primary: &Option<std::sync::Arc<egui::FontData>>) {
        if !same_primary(&self.primary, primary) {
            self.primary = primary.clone();
            self.resolved.clear();
            self.unfound.clear();
            self.faces.clear();
        }
    }

    /// Return cached faces and reserve pending lookups before the cache is unlocked.
    fn plan_lookup(
        &mut self,
        needed: Scripts,
        primary: &Option<std::sync::Arc<egui::FontData>>,
        generation: u64,
    ) -> (Vec<(String, std::sync::Arc<egui::FontData>)>, Scripts) {
        self.use_primary(primary);
        self.drop_stale_unfound(generation);
        let (mut shown, mut missing) = (Vec::new(), Scripts::NONE);
        for (s, _) in Scripts::SAMPLES {
            if !needed.contains(s) {
                continue;
            }
            match self.resolved.iter().find(|(k, _)| *k == s) {
                Some((_, Some(i))) if !shown.contains(i) => shown.push(*i),
                Some(_) => {}
                None if self.unfound.iter().any(|(k, _)| *k == s) => {}
                None => missing |= s,
            }
        }
        let out = shown.into_iter().filter_map(|i| Some((format!("names-fallback-{i}"), self.faces.get(i)?.clone()))).collect();
        let missing = missing.without(self.loading);
        self.loading |= missing;
        (out, missing)
    }
}

/// Clears a search's scripts from `loading` when it ends, also when the loader panics, so they are
/// looked for again instead of staying "loading" for good.
#[cfg(not(target_arch = "wasm32"))]
struct LoadingGuard(Scripts, Option<egui::Context>);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for LoadingGuard {
    fn drop(&mut self) {
        let mut c = name_fonts();
        c.loading = c.loading.without(self.0);
        drop(c);
        NAME_FONTS_LOADED.fetch_add(1, std::sync::atomic::Ordering::Release);
        if let Some(ctx) = &self.1 {
            ctx.request_repaint();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn name_fonts() -> std::sync::MutexGuard<'static, NameFonts> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<NameFonts>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Bumped each time faces for names finish loading off the UI thread, so the caller installs the
/// fonts again to show them.
static NAME_FONTS_LOADED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Changes when faces for names' scripts finished loading since they were asked for.
pub fn fonts_generation() -> u64 {
    // The font table's change count is part of it: a changed table makes the caller look again
    // for scripts no font showed.
    NAME_FONTS_LOADED.load(std::sync::atomic::Ordering::Acquire).wrapping_add(cadcraft_fonts::ttf::generation())
}

/// [`install_fonts`], then a face for each of `names`' scripts the interface language's fonts
/// don't cover (a Korean layer name in an English interface; a Thai, Devanagari, Arabic or Hebrew
/// drawing name), found the way drawing text finds one ([`cadcraft_fonts::ttf::fallback_for`]).
/// Faces not read yet are looked for off the UI thread; [`fonts_generation`] changes when they
/// are ready, and installing again shows them.
pub fn install_fonts_for(ctx: &egui::Context, language: &str, names: Scripts) {
    crate::mtext_editor::install_diameter_glyph(ctx);
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut fonts = cached_language_fonts(language);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let primary = fonts.font_data.get("system-ui").cloned();
        for (name, data) in name_faces(ctx, language, names, primary) {
            fonts.font_data.insert(name.clone(), data);
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                if let Some(f) = fonts.families.get_mut(&family) {
                    f.push(name.clone());
                }
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = names;
    craft_ui::fonts::load(ctx, fonts);
}

/// [`language_fonts`] for `language`, read once: installing again for another name's script or
/// when faces finish loading reuses them (a clone shares their `Arc`s) instead of reading the UI
/// and CJK font files on the UI thread again. Only the last language is kept, so trying several
/// interface languages doesn't keep a copy of the large font files for each. Fonts are installed
/// on the UI thread, so the entry is that thread's.
fn cached_language_fonts(language: &str) -> egui::FontDefinitions {
    thread_local! {
        static READ: std::cell::RefCell<Option<(String, egui::FontDefinitions)>> = const { std::cell::RefCell::new(None) };
    }
    READ.with_borrow_mut(|read| match read {
        Some((l, fonts)) if l == language => fonts.clone(),
        _ => {
            let fonts = language_fonts(language);
            *read = Some((language.to_string(), fonts.clone()));
            fonts
        }
    })
}

#[cfg(test)]
thread_local! {
    /// How many times [`language_fonts`] read the fonts on this thread (a test checks that a
    /// name's script reuses them).
    pub(crate) static LANGUAGE_FONT_READS: Cell<usize> = const { Cell::new(0) };
}

/// The faces for `names` already read, as (font name, data); scripts not looked for yet start
/// loading off the UI thread.
#[cfg(not(target_arch = "wasm32"))]
fn name_faces(
    ctx: &egui::Context,
    language: &str,
    names: Scripts,
    primary: Option<std::sync::Arc<egui::FontData>>,
) -> Vec<(String, std::sync::Arc<egui::FontData>)> {
    let mut needed = names;
    // The Korean interface's own fonts have Hangul. Whether the CJK fonts of the other interfaces
    // do reads the whole collection, so the loader thread finds that out.
    if language == "ko" {
        needed = needed.without(Scripts::HANGUL);
    }
    if language == "ar" {
        needed = needed.without(Scripts::ARABIC);
    }
    let mut c = name_fonts();
    let (out, missing) = c.plan_lookup(needed, &primary, cadcraft_fonts::ttf::generation());
    drop(c);
    if !missing.is_empty() {
        let worker_ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("ui-fonts".into()).spawn(move || {
            let _loading = LoadingGuard(missing, Some(worker_ctx));
            load_name_faces(missing, primary);
        });
        if let Err(e) = spawned {
            log::warn!("interface fonts for other scripts not loaded: {e}");
            let mut c = name_fonts();
            c.loading = c.loading.without(missing);
            drop(c);
            NAME_FONTS_LOADED.fetch_add(1, std::sync::atomic::Ordering::Release);
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }
    out
}

/// Look for faces for `missing` (off the UI thread) and record them in the cache. `primary` is the
/// interface font the search is for; if the interface changed meanwhile the answers are dropped.
#[cfg(not(target_arch = "wasm32"))]
fn load_name_faces(missing: Scripts, primary: Option<std::sync::Arc<egui::FontData>>) {
    use cadcraft_fonts::ttf::{Face, fallback_for};
    let generation = cadcraft_fonts::ttf::generation();
    let face_of_primary = primary.as_deref().and_then(|d| Face::new(std::sync::Arc::new(d.bytes().to_vec()), d.index));
    // For each script: `Ok(None)` the UI font has it, `Ok(Some)` a face that does, `Err` none does.
    let mut found: Vec<(Scripts, Result<Option<Face>, ()>)> = Vec::new();
    for (s, sample) in Scripts::SAMPLES {
        if !missing.contains(s) {
            continue;
        }
        let face = if face_of_primary.as_ref().is_some_and(|p| p.has_glyph(sample)) || (s == Scripts::HANGUL && cjk_covers_hangul()) {
            Ok(None)
        } else if let Some(f) = found.iter().filter_map(|(_, f)| f.as_ref().ok()?.as_ref()).find(|f| f.has_glyph(sample)) {
            Ok(Some(f.clone()))
        } else {
            fallback_for(sample).map(Some).ok_or(())
        };
        found.push((s, face));
    }
    let mut c = name_fonts();
    if !same_primary(&c.primary, &primary) {
        return;
    }
    let mut ids: Vec<(Face, usize)> = Vec::new();
    for (s, face) in found {
        match face {
            Err(()) => c.unfound.push((s, generation)),
            Ok(None) => c.resolved.push((s, None)),
            Ok(Some(f)) => {
                let i = match ids.iter().find(|(g, _)| *g == f) {
                    Some((_, i)) => *i,
                    None => {
                        // The bytes are shared with the font table, not copied (a CJK collection is
                        // tens of megabytes).
                        let (bytes, index) = f.data();
                        c.faces.push(std::sync::Arc::new(egui::FontData::from_blob(bytes.clone(), index)));
                        let i = c.faces.len() - 1;
                        ids.push((f, i));
                        i
                    }
                };
                c.resolved.push((s, Some(i)));
            }
        }
    }
}

/// The system interface fonts [`install_fonts`] looks for, in order; it loads the first installed
/// one ahead of egui's bundled faces.
#[cfg(not(target_arch = "wasm32"))]
fn system_ui_candidates() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc", "/Library/Fonts/Arial.ttf"]
    } else if cfg!(windows) {
        &["C:\\Windows\\Fonts\\segoeui.ttf", "C:\\Windows\\Fonts\\arial.ttf"]
    } else {
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        ]
    }
}

/// The first of the `installed` interface fonts (see [`installed`]: the candidates' own paths,
/// then the same files found elsewhere) that, for the Vietnamese interface, has the Vietnamese
/// letters: the system interface font [`install_fonts`] loads ahead of egui's faces.
#[cfg(not(target_arch = "wasm32"))]
fn ui_font_choice(
    installed: impl IntoIterator<Item = std::path::PathBuf>,
    vietnamese: bool,
    has_vietnamese: impl Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    installed.into_iter().find(|p| !vietnamese || has_vietnamese(p))
}

/// Whether `face` has every letter Vietnamese adds to Latin: the tone-marked vowels of Latin
/// Extended Additional (U+1EA0–U+1EF9), and ơ, ư, đ.
#[cfg(not(target_arch = "wasm32"))]
fn covers_vietnamese(face: &cadcraft_fonts::ttf::Face) -> bool {
    ('\u{1ea0}'..='\u{1ef9}').chain(['ơ', 'Ơ', 'ư', 'Ư', 'đ', 'Đ']).all(|c| face.has_glyph(c))
}

/// The system interface font the Vietnamese interface takes: the first installed one of
/// [`system_ui_candidates`] (where [`install_fonts`] looks, its usual path or elsewhere) whose first face (the one egui uses) has every Vietnamese letter.
/// Segoe UI, Arial, SF, DejaVu Sans and Noto Sans do; egui's bundled faces stop at Latin
/// Extended-A, so without one the interface stays English (as the web build does). Checked once.
pub fn vietnamese_font() -> Option<&'static std::path::Path> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FOUND: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                let has_vietnamese = |p: &std::path::Path| {
                    read_capped(p, MAX_UI_FONT_BYTES)
                        .and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next())
                        .is_some_and(|face| covers_vietnamese(&face))
                };
                ui_font_choice(installed(system_ui_candidates()), true, has_vietnamese)
            })
            .as_deref()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// Whether the interface in `language` shows the Vietnamese letters (Tiếng Việt in the language
/// picker): the Vietnamese interface with [`vietnamese_font`], any other when the system interface
/// font it loads is that one.
pub fn shows_vietnamese(language: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let loaded = || ui_font_choice(installed(system_ui_candidates()), false, |_| true);
        vietnamese_font().is_some_and(|v| language == "vi" || loaded().is_some_and(|p| p == v))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = language;
        false
    }
}

/// The faces `build.rs` embedded from craft-fonts that the interface loads, in order: every CJK
/// face, because file, layout and layer names can be Japanese or Chinese whatever the interface
/// shows (#513), with the interface's own face leading. A sans-serif face reads best, and a
/// Chinese interface takes the face with its own glyphs ahead of a Japanese one — a Japanese face
/// shares most ideographs but lacks the simplified-only ones (图 园 测), which would be tofu.
/// The Georgian and Hebrew faces follow in every language (egui's bundled faces carry no
/// Georgian or Hebrew glyphs, and the picker names them ქართული and עברית); العربية adds its Arabic
/// face after those, and தமிழ் its Tamil face.
fn embedded_ui_faces<'a>(faces: &[&'a cadcraft_fonts::CraftFont], language: &str) -> Vec<&'a cadcraft_fonts::CraftFont> {
    let cjk = |f: &&cadcraft_fonts::CraftFont| f.style == "Regular" && f.scripts.iter().any(|s| matches!(*s, "Jpan" | "Hans" | "Hant"));
    let mut out: Vec<_> = faces.iter().copied().filter(cjk).collect();
    out.sort_by_key(|f| !f.family.contains("Gothic") && !f.family.contains("Sans"));
    if language.starts_with("zh") {
        out.sort_by_key(|f| !f.scripts.contains(&"Hans"));
    }
    if language == "ja" {
        out.sort_by_key(|f| !f.scripts.contains(&"Jpan"));
    }
    out.extend(faces.iter().copied().filter(|f| f.style == "Regular" && f.scripts.contains(&"Geor")));
    out.extend(faces.iter().copied().filter(|f| f.style == "Regular" && f.scripts.contains(&"Hebr")));
    if language == "ar" {
        out.extend(faces.iter().copied().filter(|f| f.style == "Regular" && f.scripts.contains(&"Arab")));
    }
    if language == "ta" {
        out.extend(faces.iter().copied().filter(|f| f.style == "Regular" && f.scripts.contains(&"Taml")));
    }
    out
}

/// Largest interface font file read or embedded face copied (CJK collections are 15–60 MB).
const MAX_UI_FONT_BYTES: u64 = 96 * 1024 * 1024;

/// Whether `path` is a font file [`read_capped`] can take: it opens and holds 1 byte to
/// [`MAX_UI_FONT_BYTES`]. The font finders keep the first candidate that passes, so an empty,
/// oversized or unreadable one doesn't hide the readable ones after it.
#[cfg(not(target_arch = "wasm32"))]
fn openable(path: &std::path::Path) -> bool {
    std::fs::File::open(path).and_then(|f| f.metadata()).is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() <= MAX_UI_FONT_BYTES)
}

/// The first of `candidates` ([`installed`]) that is [`openable`].
#[cfg(not(target_arch = "wasm32"))]
fn first_font(candidates: &[&str]) -> Option<std::path::PathBuf> {
    installed(candidates).find(|p| openable(p))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_capped(path: &std::path::Path, max: u64) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len == 0 || len > max {
        return None;
    }
    // Enforce the cap during the read too, even if the file grows after metadata was read.
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes).ok()?;
    (!bytes.is_empty() && bytes.len() as u64 <= max).then_some(bytes)
}

/// The files among `candidates` this system has: those at their absolute paths (where the OS or
/// common packages put fonts), then the files with the same stems wherever the system keeps its
/// fonts (NixOS, Guix and Flatpak keep them outside /usr/share/fonts; the fonts crate looks where
/// fontconfig does, #674).
#[cfg(not(target_arch = "wasm32"))]
fn installed<'a>(candidates: &'a [&'a str]) -> impl Iterator<Item = std::path::PathBuf> + 'a {
    // The usual places first: the font database is only asked when a caller needs more than they
    // hold, because its first use walks every font directory on the machine.
    let direct = candidates.iter().map(std::path::PathBuf::from).filter(|p| p.is_file());
    let mut seen: Vec<std::path::PathBuf> = Vec::new();
    let by_stem =
        candidates.iter().filter_map(|c| std::path::Path::new(c).file_stem()?.to_str()).filter_map(cadcraft_fonts::ttf::installed_font_path).filter(
            move |p| {
                !candidates.iter().any(|c| std::path::Path::new(c) == p) && !seen.contains(p) && {
                    seen.push(p.clone());
                    true
                }
            },
        );
    direct.chain(by_stem)
}

/// An installed font with Chinese characters, for the Chinese interface; fonts are never bundled
/// (only looked for where the OS or common packages put them). Checked once.
pub fn cjk_font() -> Option<&'static std::path::Path> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FOUND: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                let candidates: &[&str] = if cfg!(target_os = "macos") {
                    &["/System/Library/Fonts/PingFang.ttc", "/System/Library/Fonts/STHeiti Light.ttc", "/System/Library/Fonts/Hiragino Sans GB.ttc"]
                } else if cfg!(windows) {
                    &["C:\\Windows\\Fonts\\msyh.ttc", "C:\\Windows\\Fonts\\msyh.ttf", "C:\\Windows\\Fonts\\simsun.ttc"]
                } else {
                    &[
                        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
                        "/usr/share/fonts/opentype/noto/NotoSansCJKsc-Regular.otf",
                        "/usr/local/share/fonts/noto/NotoSansCJK-Regular.ttc",
                        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
                        "/usr/share/fonts/wqy-microhei/wqy-microhei.ttc",
                        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
                        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
                    ]
                };
                first_font(candidates)
            })
            .as_deref()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// An installed font with Arabic glyphs, for the العربية interface; fonts are never bundled
/// (only looked for where the OS or common packages put them). Checked once.
pub fn arabic_font() -> Option<&'static std::path::Path> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FOUND: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                let candidates: &[&str] = if cfg!(target_os = "macos") {
                    &[
                        "/System/Library/Fonts/GeezaPro.ttc",
                        "/System/Library/Fonts/Supplemental/Geeza Pro.ttf",
                        "/System/Library/Fonts/Supplemental/Al Nile.ttc",
                        "/System/Library/Fonts/Supplemental/Baghdad.ttf",
                    ]
                } else if cfg!(windows) {
                    &[
                        "C:\\Windows\\Fonts\\segoeui.ttf",
                        "C:\\Windows\\Fonts\\tahoma.ttf",
                        "C:\\Windows\\Fonts\\trado.ttf",
                        "C:\\Windows\\Fonts\\arabtype.ttf",
                        "C:\\Windows\\Fonts\\arial.ttf",
                    ]
                } else {
                    &[
                        "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
                        "/usr/share/fonts/noto/NotoSansArabic-Regular.ttf",
                        "/usr/share/fonts/opentype/noto/NotoSansArabic-Regular.ttf",
                        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                        "/usr/share/fonts/TTF/DejaVuSans.ttf",
                        "/usr/share/fonts/truetype/amiri/Amiri-Regular.ttf",
                        "/usr/share/fonts/truetype/kacst/KacstOne.ttf",
                    ]
                };
                first_font(candidates)
            })
            .as_deref()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// The Hebrew letters the עברית interface shows: its catalog and its own name.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn hebrew_letters() -> &'static std::collections::BTreeSet<char> {
    static LETTERS: std::sync::OnceLock<std::collections::BTreeSet<char>> = std::sync::OnceLock::new();
    LETTERS.get_or_init(|| {
        include_str!("i18n/he.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split('\t').nth(2))
            .flat_map(str::chars)
            .chain("עברית".chars())
            .filter(|c| ('\u{05d0}'..='\u{05ea}').contains(c))
            .collect()
    })
}

/// Whether `face` has every Hebrew letter the עברית interface shows (rejects malformed fonts and
/// Latin-only faces).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn covers_hebrew(face: &cadcraft_fonts::ttf::Face) -> bool {
    hebrew_letters().iter().all(|c| face.has_glyph(*c))
}

/// The first face of a font file (the one egui uses) when it covers the עברית interface.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn hebrew_face(bytes: std::sync::Arc<Vec<u8>>) -> Option<cadcraft_fonts::ttf::Face> {
    cadcraft_fonts::ttf::faces(&bytes).into_iter().find(covers_hebrew)
}

#[cfg(not(target_arch = "wasm32"))]
fn first_hebrew_face(paths: impl IntoIterator<Item = std::path::PathBuf>, max_bytes: u64) -> Option<cadcraft_fonts::ttf::Face> {
    paths.into_iter().find_map(|p| read_capped(&p, max_bytes).and_then(|bytes| hebrew_face(std::sync::Arc::new(bytes))))
}

/// An installed font with Hebrew glyphs, for the עברית interface; fonts are never bundled
/// (only looked for where the OS or common packages put them). Caches the validated face so
/// capability checks (`can_show("he")`) and `install_fonts` observe the exact same font data.
pub fn hebrew_font() -> Option<&'static cadcraft_fonts::ttf::Face> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FOUND: std::sync::OnceLock<Option<cadcraft_fonts::ttf::Face>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                let candidates: &[&str] = if cfg!(target_os = "macos") {
                    &[
                        "/System/Library/Fonts/SFHebrew.ttf",
                        "/System/Library/Fonts/Supplemental/ArialHB.ttc",
                        "/System/Library/Fonts/Supplemental/Raanana.ttc",
                        "/Library/Fonts/Arial.ttf",
                    ]
                } else if cfg!(windows) {
                    &[
                        "C:\\Windows\\Fonts\\segoeui.ttf",
                        "C:\\Windows\\Fonts\\tahoma.ttf",
                        "C:\\Windows\\Fonts\\arial.ttf",
                        "C:\\Windows\\Fonts\\david.ttf",
                    ]
                } else {
                    &[
                        "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
                        "/usr/share/fonts/noto/NotoSansHebrew-Regular.ttf",
                        "/usr/share/fonts/opentype/noto/NotoSansHebrew-Regular.ttf",
                        "/usr/share/fonts/google-noto-vf/NotoSansHebrew[wdth,wght].ttf",
                        "/usr/share/fonts/truetype/noto/NotoSansHebrew[wdth,wght].ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                        "/usr/share/fonts/TTF/DejaVuSans.ttf",
                        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
                    ]
                };
                first_hebrew_face(installed(candidates), MAX_UI_FONT_BYTES)
            })
            .as_ref()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// The Tamil letters the Tamil interface shows: its catalog and its own name.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn tamil_letters() -> &'static std::collections::BTreeSet<char> {
    static LETTERS: std::sync::OnceLock<std::collections::BTreeSet<char>> = std::sync::OnceLock::new();
    LETTERS.get_or_init(|| {
        include_str!("i18n/ta.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split('\t').nth(2))
            .flat_map(str::chars)
            .chain("தமிழ்".chars())
            .filter(|c| ('\u{0b80}'..='\u{0bff}').contains(c))
            .collect()
    })
}

/// Whether `face` has every Tamil letter the Tamil interface shows (rejects malformed fonts and
/// faces without Tamil).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn covers_tamil(face: &cadcraft_fonts::ttf::Face) -> bool {
    tamil_letters().iter().all(|c| face.has_glyph(*c))
}

/// An installed font with the Tamil letters, for the தமிழ் interface; fonts are never bundled
/// (only looked for where the OS or common packages put them). The file's first face, the one
/// egui uses, must have every Tamil letter the interface shows. Checked once.
pub fn tamil_font() -> Option<&'static std::path::Path> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FOUND: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                let candidates: &[&str] = if cfg!(target_os = "macos") {
                    &[
                        "/System/Library/Fonts/Supplemental/Tamil Sangam MN.ttc",
                        "/System/Library/Fonts/Tamil Sangam MN.ttc",
                        "/System/Library/Fonts/Supplemental/Tamil MN.ttc",
                        "/System/Library/Fonts/Supplemental/InaiMathi-MN.ttc",
                    ]
                } else if cfg!(windows) {
                    &[
                        "C:\\Windows\\Fonts\\Nirmala.ttc",
                        "C:\\Windows\\Fonts\\Nirmala.ttf",
                        "C:\\Windows\\Fonts\\latha.ttf",
                        "C:\\Windows\\Fonts\\vijaya.ttf",
                    ]
                } else {
                    &[
                        "/usr/share/fonts/truetype/noto/NotoSansTamil-Regular.ttf",
                        "/usr/share/fonts/noto/NotoSansTamil-Regular.ttf",
                        "/usr/share/fonts/google-noto/NotoSansTamil-Regular.ttf",
                        "/usr/share/fonts/google-noto-vf/NotoSansTamil[wght].ttf",
                        "/usr/share/fonts/truetype/noto/NotoSansTamilUI-Regular.ttf",
                        "/usr/share/fonts/truetype/lohit-tamil/Lohit-Tamil.ttf",
                        "/usr/share/fonts/lohit-tamil/Lohit-Tamil.ttf",
                        "/usr/share/fonts/truetype/samyak-fonts/Samyak-Tamil.ttf",
                    ]
                };
                let covers = |p: &std::path::Path| {
                    read_capped(p, MAX_UI_FONT_BYTES)
                        .and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next())
                        .is_some_and(|face| covers_tamil(&face))
                };
                candidates.iter().map(std::path::PathBuf::from).find(|p| covers(p))
            })
            .as_deref()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// Whether the interface in `language` shows the Tamil letters (தமிழ் in the language picker): only
/// the Tamil interface loads a Tamil font, so only it does.
pub fn shows_tamil(language: &str) -> bool {
    language == "ta" && can_show("ta")
}

/// Japanese font files to try, in order, for Japanese names in a non-Chinese interface: Hiragino
/// on macOS, Yu Gothic/Meiryo/MS Gothic on Windows, IPA Gothic on Linux/FreeBSD.
fn japanese_fonts() -> &'static [&'static str] {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if cfg!(target_os = "macos") {
            &["/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc", "/System/Library/Fonts/Hiragino Sans GB.ttc"]
        } else if cfg!(windows) {
            &["C:\\Windows\\Fonts\\YuGothR.ttc", "C:\\Windows\\Fonts\\meiryo.ttc", "C:\\Windows\\Fonts\\msgothic.ttc"]
        } else {
            &[
                "/usr/share/fonts/opentype/ipafont-gothic/ipagp.ttf",
                "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
                "/usr/share/fonts/ipa-pgothic/ipagp.ttf",
                "/usr/share/fonts/vl-gothic/VL-PGothic-Regular.ttf",
            ]
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        &[]
    }
}

/// The Hangul letters the Korean interface shows: its catalog and its own name.
fn hangul_letters() -> &'static std::collections::BTreeSet<char> {
    static LETTERS: std::sync::OnceLock<std::collections::BTreeSet<char>> = std::sync::OnceLock::new();
    LETTERS.get_or_init(|| {
        include_str!("i18n/ko.tsv")
            .lines()
            .filter_map(|line| line.split('\t').nth(2))
            .flat_map(str::chars)
            .chain("한국어".chars())
            .filter(|c| matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{a960}'..='\u{a97f}' | '\u{ac00}'..='\u{d7ff}'))
            .collect()
    })
}

/// Whether `face` has every Hangul letter the Korean interface shows (rejects malformed fonts
/// and Chinese- or Japanese-only faces).
fn covers_hangul(face: &cadcraft_fonts::ttf::Face) -> bool {
    hangul_letters().iter().all(|c| face.has_glyph(*c))
}

/// The first face of a font file (the one egui uses) when it covers the Korean interface.
fn korean_face(bytes: std::sync::Arc<Vec<u8>>) -> Option<cadcraft_fonts::ttf::Face> {
    cadcraft_fonts::ttf::faces(&bytes).into_iter().find(covers_hangul)
}

/// Whether the CJK fonts [`install_fonts`] loads in every language already show Hangul (Noto Sans
/// CJK, Microsoft YaHei, PingFang do). Only asked about Korean, so other interfaces never read the
/// font twice. Checked once.
pub fn cjk_covers_hangul() -> bool {
    static COVERS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COVERS.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // egui uses a collection's first face, and each letter from the first font with it.
            let first_covers = |p: &std::path::Path| {
                read_capped(p, MAX_UI_FONT_BYTES)
                    .and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next())
                    .is_some_and(|face| covers_hangul(&face))
            };
            if cjk_font().is_some_and(first_covers) {
                return true;
            }
        }
        cadcraft_fonts::CRAFT_FONTS
            .iter()
            .filter(|f| f.style == "Regular" && f.scripts.iter().any(|s| matches!(*s, "Jpan" | "Hans" | "Hant")))
            .any(|f| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(f.bytes.to_vec())).first().is_some_and(covers_hangul))
    })
}

/// Whether `c` is a character in a Japanese script (kana, kanji, Japanese punctuation or
/// full-width forms). The catalog's few Latin symbols (`⌘`, `ƒ`) are not the Japanese font's job.
pub(crate) fn is_japanese_ui_char(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}')
}

/// The Japanese letters the Japanese interface shows: its catalog and its own name.
fn japanese_letters() -> &'static std::collections::BTreeSet<char> {
    static LETTERS: std::sync::OnceLock<std::collections::BTreeSet<char>> = std::sync::OnceLock::new();
    LETTERS.get_or_init(|| {
        include_str!("i18n/ja.tsv")
            .lines()
            .filter_map(|line| line.split('\t').nth(2))
            .flat_map(str::chars)
            .chain("日本語".chars())
            .filter(|c| is_japanese_ui_char(*c))
            .collect()
    })
}

/// Whether `face` has every Japanese letter the Japanese interface shows (rejects Latin-only
/// faces and faces with kanji but no kana).
fn covers_japanese(face: &cadcraft_fonts::ttf::Face) -> bool {
    japanese_letters().iter().all(|c| face.has_glyph(*c))
}

/// The first face of a font file (the one egui installs without an index) when it covers the
/// Japanese interface.
fn first_japanese_face(bytes: std::sync::Arc<Vec<u8>>) -> Option<cadcraft_fonts::ttf::Face> {
    cadcraft_fonts::ttf::faces(&bytes).into_iter().next().filter(covers_japanese)
}

/// The face of a Japanese font file that [`install_fonts`] loads: the first face covering the
/// interface if a collection has one, else the first face (as before, for names it can still
/// draw).
fn installed_japanese_face_from(bytes: std::sync::Arc<Vec<u8>>) -> Option<cadcraft_fonts::ttf::Face> {
    let faces = cadcraft_fonts::ttf::faces(&bytes);
    let matched = faces.iter().find(|face| covers_japanese(face)).cloned();
    matched.or_else(|| faces.into_iter().next())
}

/// The face of the first installed Japanese font [`japanese_fonts`] that covers the interface,
/// else the first face that parses. Its collection index is kept so egui draws the face the gate
/// checked. Checked once; collections are scanned with the fonts crate's face-count cap and reads
/// are capped.
#[cfg(not(target_arch = "wasm32"))]
fn installed_japanese_face() -> Option<&'static cadcraft_fonts::ttf::Face> {
    static FOUND: std::sync::OnceLock<Option<cadcraft_fonts::ttf::Face>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let mut fallback = None;
            for path in installed(japanese_fonts()) {
                let Some(bytes) = read_capped(&path, MAX_UI_FONT_BYTES) else { continue };
                let Some(face) = installed_japanese_face_from(std::sync::Arc::new(bytes)) else { continue };
                if covers_japanese(&face) {
                    return Some(face);
                }
                if fallback.is_none() {
                    fallback = Some(face);
                }
            }
            fallback
        })
        .as_ref()
}

/// Whether the installed Japanese font covers the interface.
#[cfg(not(target_arch = "wasm32"))]
pub fn japanese_font_covers() -> bool {
    installed_japanese_face().is_some_and(covers_japanese)
}

/// The web build has no file system, so it has no installed face to check: the Japanese gate
/// relies on the CJK face the build embeds (as [`cjk_covers_japanese`] does).
#[cfg(target_arch = "wasm32")]
pub fn japanese_font_covers() -> bool {
    false
}

/// Whether the CJK fonts [`install_fonts`] loads in every language already show Japanese
/// (Noto Sans CJK's first face is Japanese; PingFang and Microsoft YaHei carry kana too). The
/// CJK file is installed without a collection index, so only its first face counts. Only
/// asked about Japanese, so other interfaces never read the font twice. Checked once.
pub fn cjk_covers_japanese() -> bool {
    static COVERS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COVERS.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if cjk_font()
                .is_some_and(|path| read_capped(path, MAX_UI_FONT_BYTES).and_then(|bytes| first_japanese_face(std::sync::Arc::new(bytes))).is_some())
            {
                return true;
            }
        }
        cadcraft_fonts::CRAFT_FONTS
            .iter()
            .filter(|f| f.style == "Regular" && f.scripts.iter().any(|s| matches!(*s, "Jpan" | "Hans" | "Hant")))
            .any(|f| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(f.bytes.to_vec())).first().is_some_and(covers_japanese))
    })
}

/// A Hangul font for the Korean interface when the CJK fonts don't cover it: a Korean face from
/// the optional craft-fonts input, else one installed where the OS or common packages put it.
/// Nothing is bundled or downloaded; without one the interface stays English. Only looked for
/// when Korean is asked about. Checked once; collections are scanned with the fonts crate's
/// face-count cap and reads are capped.
pub fn korean_font() -> Option<&'static cadcraft_fonts::ttf::Face> {
    static FOUND: std::sync::OnceLock<Option<cadcraft_fonts::ttf::Face>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            for font in cadcraft_fonts::CRAFT_FONTS.iter().filter(|f| f.scripts.iter().any(|s| matches!(*s, "Hang" | "Kore"))) {
                if font.bytes.len() as u64 > MAX_UI_FONT_BYTES {
                    continue;
                }
                if let Some(face) = korean_face(std::sync::Arc::new(font.bytes.to_vec())) {
                    return Some(face);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let candidates: &[&str] = if cfg!(target_os = "macos") {
                    &[
                        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                        "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
                        "/Library/Fonts/NanumGothic.ttf",
                    ]
                } else if cfg!(windows) {
                    &["C:\\Windows\\Fonts\\malgun.ttf", "C:\\Windows\\Fonts\\gulim.ttc"]
                } else {
                    &[
                        "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
                        "/usr/share/fonts/nanum/NanumGothic.ttf",
                        "/usr/share/fonts/opentype/noto/NotoSansCJKkr-Regular.otf",
                        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
                        "/usr/local/share/fonts/nanum/NanumGothic.ttf",
                        "/usr/local/share/fonts/noto/NotoSansCJK-Regular.ttc",
                    ]
                };
                for path in installed(candidates) {
                    if let Some(face) = read_capped(&path, MAX_UI_FONT_BYTES).and_then(|bytes| korean_face(std::sync::Arc::new(bytes))) {
                        return Some(face);
                    }
                }
            }
            None
        })
        .as_ref()
}

/// Whether the interface in `language` shows Hangul (the Korean name in the language picker):
/// in every language when the CJK fonts cover it, in a Korean interface with [`korean_font`].
pub fn shows_hangul(language: &str) -> bool {
    cjk_covers_hangul() || (language == "ko" && korean_font().is_some())
}

/// Whether the interface in `language` shows Japanese (the Japanese name in the language
/// picker): in every language but Chinese when the installed Japanese or CJK fonts cover it, in a
/// Chinese interface only while the CJK font does (it skips the Japanese face).
pub fn shows_japanese(language: &str) -> bool {
    cjk_covers_japanese() || (!language.starts_with("zh") && japanese_font_covers())
}

/// Whether the interface can show `language` without missing-glyph boxes: Chinese needs a font
/// with its glyphs (installed, or the CJK face this build embedded from craft-fonts), Japanese and
/// Korean a font with their kana/kanji and Hangul, العربية an installed Arabic font or the
/// embedded Arabic face, Tiếng Việt a system interface font with its tone-marked letters
/// ([`vietnamese_font`]), ქართული the embedded Georgian face, தமிழ் an installed Tamil font
/// ([`tamil_font`]) or the embedded Tamil face.
pub fn can_show(language: &str) -> bool {
    match language {
        "ko" => shows_hangul("ko"),
        "ja" => shows_japanese("ja"),
        "vi" => vietnamese_font().is_some(),
        "ar" => arabic_font().is_some() || embedded_script("Arab"),
        "he" => hebrew_font().is_some() || embedded_script("Hebr"),
        "ka" => embedded_script("Geor"),
        "ta" => tamil_font().is_some() || embedded_script("Taml"),
        l if l.starts_with("zh") => cjk_font().is_some() || embedded_script("Hans") || embedded_script("Hant"),
        _ => true,
    }
}

/// Whether a face this build embedded from craft-fonts carries `script` (ISO 15924). The web
/// build has no system fonts, so there the interface rides on the embedded faces alone; the
/// Korean gate already asks this way ([`korean_font`]) and Arabic and Chinese match it. Only a
/// build made with `CRAFT_FONTS_DIR` embeds any (`build.rs`), so the rest is unchanged.
fn embedded_script(script: &str) -> bool {
    any_script(cadcraft_fonts::CRAFT_FONTS, script)
}

/// Whether any face of `faces` carries `script` (ISO 15924), the question [`embedded_script`]
/// asks of the table this build embedded.
fn any_script(faces: &[cadcraft_fonts::CraftFont], script: &str) -> bool {
    faces.iter().any(|f| f.style == "Regular" && f.scripts.contains(&script))
}

/// egui's visuals for `theme`, from its tokens.
fn visuals(theme: Theme) -> Visuals {
    let t = Tokens::of(theme);
    let mut v = match theme {
        Theme::Dark => Visuals::dark(),
        Theme::Light => Visuals::light(),
    };
    v.panel_fill = t.panel;
    v.window_fill = t.chrome;
    v.extreme_bg_color = t.field;
    v.faint_bg_color = t.chrome_dark;
    v.override_text_color = Some(t.text);
    v.widgets.noninteractive.bg_fill = t.panel;
    v.widgets.noninteractive.fg_stroke.color = t.text;
    v.widgets.noninteractive.bg_stroke.color = t.border;
    v.widgets.inactive.bg_fill = t.control;
    v.widgets.inactive.weak_bg_fill = t.control;
    v.widgets.inactive.fg_stroke.color = t.text;
    v.widgets.hovered.bg_fill = t.control_hover;
    v.widgets.hovered.weak_bg_fill = t.control_hover;
    v.widgets.active.bg_fill = t.accent;
    v.widgets.active.weak_bg_fill = t.accent;
    v.selection.bg_fill = t.select_bg;
    v.window_stroke = egui::Stroke::new(1.0, t.border);
    let shadow = Color32::from_black_alpha(if theme == Theme::Dark { 90 } else { 40 });
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 4], blur: 12, spread: 0, color: shadow };
    v.window_corner_radius = egui::CornerRadius::same(6);
    v.menu_corner_radius = egui::CornerRadius::same(5);
    v
}

/// Install the styles of both themes and show `theme` (egui's own widgets, popups and menus
/// follow it; our own painting follows [`Tokens::get`]). `follow_system` is true for the
/// [`ThemePref::System`] choice, whose `theme` was resolved from the OS report.
pub fn apply(ctx: &egui::Context, theme: Theme, follow_system: bool) {
    set_active(theme);
    ctx.set_visuals_of(Theme::Dark, visuals(Theme::Dark));
    ctx.set_visuals_of(Theme::Light, visuals(Theme::Light));
    // A System choice keeps egui's own System preference: a concrete Light/Dark would pin the native
    // window appearance (winit then stops reporting OS changes) and the app would never follow again.
    ctx.set_theme(if follow_system { egui::ThemePreference::System } else { egui::ThemePreference::from(theme) });
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(6.0, 3.0);
        s.spacing.interact_size.y = 20.0;
        s.text_styles.insert(egui::TextStyle::Body, body());
        s.text_styles.insert(egui::TextStyle::Button, body());
        s.text_styles.insert(egui::TextStyle::Small, small());
        s.text_styles.insert(egui::TextStyle::Monospace, mono());
    });
}

#[cfg(test)]
mod tests {
    use super::Scripts;

    /// An empty font file found first doesn't hide a readable one after it: the CJK, Arabic and
    /// Japanese fonts are kept only when [`super::read_capped`] can take them.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unreadable_first_candidate_does_not_hide_the_next() {
        let dir = std::env::temp_dir().join(format!("cadcraft-theme-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (empty, good) = (dir.join("CadcraftEmptyTestFont.ttf"), dir.join("CadcraftGoodTestFont.ttf"));
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&good, b"not empty").unwrap();
        let (e, g) = (empty.to_string_lossy().into_owned(), good.to_string_lossy().into_owned());
        let found = super::first_font(&[e.as_str(), g.as_str()]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, Some(good));
    }

    /// The system interface font loaded: the first installed one, and for Vietnamese the first
    /// installed one with its letters (a later one when the first lacks them), including one
    /// found away from the candidates' own paths (a NixOS store path).
    #[test]
    fn the_vietnamese_interface_takes_the_first_installed_font_with_its_letters() {
        use std::path::{Path, PathBuf};
        let installed = || ["b.ttf", "c.ttf", "/nix/store/x/DejaVuSans.ttf"].map(PathBuf::from);
        let has_vietnamese = |p: &Path| p != Path::new("b.ttf");
        assert_eq!(super::ui_font_choice(installed(), false, has_vietnamese), Some(PathBuf::from("b.ttf")));
        assert_eq!(super::ui_font_choice(installed(), true, has_vietnamese), Some(PathBuf::from("c.ttf")));
        let only_found = |p: &Path| p.starts_with("/nix");
        assert_eq!(super::ui_font_choice(installed(), true, only_found), Some(PathBuf::from("/nix/store/x/DejaVuSans.ttf")));
        assert_eq!(super::ui_font_choice(installed(), true, |_| false), None);
    }

    /// Per-script installation keeps the Vietnamese primary face and cached language choice.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn vietnamese_primary_survives_installing_name_scripts() {
        let Some(_) = super::vietnamese_font() else { return };
        let ctx = egui::Context::default();
        super::install_fonts_for(&ctx, "vi", super::Scripts::THAI);
        let fonts = super::cached_language_fonts("vi");
        let data = fonts.font_data.get("system-ui").expect("Vietnamese primary");
        let face = cadcraft_fonts::ttf::Face::new(std::sync::Arc::new(data.font.as_ref().as_ref().to_vec()), data.index).expect("valid face");
        assert!(super::covers_vietnamese(&face));
        assert_eq!(fonts.families[&egui::FontFamily::Proportional].first().map(String::as_str), Some("system-ui"));
        // A second installation must still choose the same language's primary face.
        super::install_fonts_for(&ctx, "vi", super::Scripts::NONE);
        assert!(std::sync::Arc::ptr_eq(data, &super::cached_language_fonts("vi").font_data["system-ui"]));
    }
    use cadcraft_fonts::CraftFont;

    /// A face shaped like `build.rs` writes them, with no font file (as in `cadcraft-fonts`).
    fn face(family: &'static str, scripts: &'static [&'static str]) -> CraftFont {
        CraftFont { family, style: "Regular", scripts, bytes: &[] }
    }

    fn families<'a>(faces: &[&'a CraftFont]) -> Vec<&'a str> {
        faces.iter().map(|f| f.family).collect()
    }

    /// A Windows Unicode BMP `cmap` table with one format 4 subtable mapping `pairs`
    /// (sorted code points to nonzero glyph ids).
    fn cmap_table(pairs: &[(u16, u16)]) -> Vec<u8> {
        assert!(pairs.windows(2).all(|w| w[0].0 < w[1].0) && pairs.iter().all(|&(_, g)| g != 0));
        let seg_count = pairs.len() + 1; // the 0xFFFF terminator
        let mut subtable = Vec::new();
        subtable.extend_from_slice(&4u16.to_be_bytes());
        subtable.extend_from_slice(&u16::try_from(16 + 8 * seg_count).unwrap().to_be_bytes());
        subtable.extend_from_slice(&0u16.to_be_bytes());
        subtable.extend_from_slice(&u16::try_from(2 * seg_count).unwrap().to_be_bytes());
        let mut power = 1u16;
        let mut entry_selector = 0u16;
        while power * 2 <= u16::try_from(seg_count).unwrap() {
            power *= 2;
            entry_selector += 1;
        }
        subtable.extend_from_slice(&(2 * power).to_be_bytes());
        subtable.extend_from_slice(&entry_selector.to_be_bytes());
        subtable.extend_from_slice(&(u16::try_from(2 * seg_count).unwrap() - 2 * power).to_be_bytes());
        for (code, _) in pairs {
            subtable.extend_from_slice(&code.to_be_bytes());
        }
        subtable.extend_from_slice(&0xffffu16.to_be_bytes());
        subtable.extend_from_slice(&0u16.to_be_bytes());
        for (code, _) in pairs {
            subtable.extend_from_slice(&code.to_be_bytes());
        }
        subtable.extend_from_slice(&0xffffu16.to_be_bytes());
        for (code, glyph) in pairs {
            subtable.extend_from_slice(&glyph.wrapping_sub(*code).to_be_bytes());
        }
        subtable.extend_from_slice(&1u16.to_be_bytes()); // 0xFFFF wraps to glyph 0.
        for _ in 0..seg_count {
            subtable.extend_from_slice(&0u16.to_be_bytes());
        }
        let mut table = Vec::new();
        table.extend_from_slice(&0u16.to_be_bytes());
        table.extend_from_slice(&1u16.to_be_bytes());
        table.extend_from_slice(&3u16.to_be_bytes()); // Windows
        table.extend_from_slice(&1u16.to_be_bytes()); // Unicode BMP
        table.extend_from_slice(&12u32.to_be_bytes());
        table.extend_from_slice(&subtable);
        table
    }

    /// A TrueType collection with one face per entry; a `None` face has no tables.
    fn collection(cmaps: &[Option<Vec<u8>>]) -> Vec<u8> {
        let mut dir_offsets = Vec::with_capacity(cmaps.len());
        let mut cursor = 12 + 4 * cmaps.len();
        for cmap in cmaps {
            dir_offsets.push(cursor);
            cursor += 12 + if cmap.is_some() { 16 } else { 0 };
        }
        let mut tables = Vec::with_capacity(cmaps.len());
        for cmap in cmaps {
            if let Some(bytes) = cmap {
                cursor = (cursor + 3) & !3;
                tables.push(Some((cursor, bytes.len())));
                cursor += bytes.len();
            } else {
                tables.push(None);
            }
        }
        let mut out = Vec::with_capacity(cursor);
        out.extend_from_slice(b"ttcf");
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&(cmaps.len() as u32).to_be_bytes());
        for offset in &dir_offsets {
            out.extend_from_slice(&(*offset as u32).to_be_bytes());
        }
        for (cmap, table) in cmaps.iter().zip(&tables) {
            out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
            out.extend_from_slice(&u16::from(cmap.is_some()).to_be_bytes());
            out.extend_from_slice(&(if cmap.is_some() { 16u16 } else { 0 }).to_be_bytes());
            out.extend_from_slice(&0u16.to_be_bytes());
            out.extend_from_slice(&0u16.to_be_bytes());
            if let (Some(_), Some((offset, length))) = (cmap, table) {
                out.extend_from_slice(b"cmap");
                out.extend_from_slice(&0u32.to_be_bytes());
                out.extend_from_slice(&(*offset as u32).to_be_bytes());
                out.extend_from_slice(&(*length as u32).to_be_bytes());
            }
        }
        for (cmap, table) in cmaps.iter().zip(&tables) {
            if let (Some(bytes), Some((offset, _))) = (cmap, table) {
                out.resize(*offset, 0);
                out.extend_from_slice(bytes);
            }
        }
        out
    }

    fn japanese_cmap() -> Vec<u8> {
        let pairs: Vec<_> = super::japanese_letters()
            .iter()
            .enumerate()
            .map(|(i, c)| (u16::try_from(u32::from(*c)).expect("Japanese catalog is BMP"), u16::try_from(i + 1).unwrap()))
            .collect();
        cmap_table(&pairs)
    }

    /// A collection whose face 0 is Latin-only and face 1 covers the Japanese catalog: the
    /// Japanese install selects and installs face 1, while the shared CJK path, installed at
    /// face 0, must not accept the nonzero face.
    #[test]
    fn japanese_gate_installs_the_face_it_accepts_from_a_collection() {
        let bytes = std::sync::Arc::new(collection(&[Some(cmap_table(&[(u16::from(b'A'), 1)])), Some(japanese_cmap())]));
        let selected = super::installed_japanese_face_from(bytes.clone()).expect("the collection parses");
        assert_eq!(selected.index, 1, "the install selects the face covering Japanese");
        assert!(super::covers_japanese(&selected));
        let installed = super::face_font_data(&selected);
        assert_eq!(installed.index, selected.index, "egui must draw the face the gate checked");
        assert!(super::first_japanese_face(bytes.clone()).is_none(), "face 0 alone does not cover Japanese");
        let first = cadcraft_fonts::ttf::faces(&bytes).into_iter().next().expect("face 0 parses");
        assert_eq!(first.index, 0);
        assert!(!super::covers_japanese(&first));
        // With no covering face the install keeps face 0, and the gate asks that same face.
        let latin_only = std::sync::Arc::new(collection(&[Some(cmap_table(&[(u16::from(b'A'), 1)])), None]));
        let fallback = super::installed_japanese_face_from(latin_only).expect("face 0 parses");
        assert_eq!(fallback.index, 0);
        assert!(!super::covers_japanese(&fallback), "an unvalidated face is not accepted");
    }

    /// Names' scripts: each script the interface may need a face for, once per name, and none
    /// for Latin or CJK text (every interface loads CJK faces already).
    #[test]
    fn scripts_of_names() {
        assert_eq!(Scripts::of("Floor plan 2"), Scripts::NONE);
        assert_eq!(Scripts::of("图纸A図面"), Scripts::NONE, "CJK is loaded for every language");
        assert_eq!(Scripts::of("도면"), Scripts::HANGUL);
        assert_eq!(Scripts::of("แผนผัง"), Scripts::THAI);
        assert_eq!(Scripts::of("नक्शा"), Scripts::DEVANAGARI);
        assert_eq!(Scripts::of("مخطط"), Scripts::ARABIC);
        assert_eq!(Scripts::of("תוכנית"), Scripts::HEBREW);
        let mixed = Scripts::of("Plan 도면 תוכנית");
        assert!(mixed.contains(Scripts::HANGUL) && mixed.contains(Scripts::HEBREW) && !mixed.contains(Scripts::THAI));
        assert!(Scripts::of("").is_empty());
    }

    /// A byte order mark can lead any name; it is not Arabic (review on #768).
    #[test]
    fn a_bom_in_a_layer_name_is_not_arabic() {
        assert_eq!(Scripts::of("\u{FEFF}Layer1"), Scripts::NONE);
        assert_eq!(Scripts::of("\u{FEFF}\u{0639}"), Scripts::ARABIC);
        assert_eq!(Scripts::of_char('\u{FE70}'), Scripts::ARABIC);
        assert_eq!(Scripts::of_char('\u{FEFE}'), Scripts::ARABIC);
    }

    /// Syriac, Thaana and NKo sit between the Arabic blocks; they need their own fonts (review on
    /// #768).
    #[test]
    fn syriac_is_not_arabic() {
        for c in ['\u{0710}', '\u{0780}', '\u{07C0}', '\u{0840}', '\u{0860}'] {
            assert_eq!(Scripts::of_char(c), Scripts::NONE, "{c:?}");
        }
        for c in ['\u{0600}', '\u{06FF}', '\u{0750}', '\u{077F}', '\u{08A0}', '\u{08FF}', '\u{FB50}', '\u{FDFF}'] {
            assert_eq!(Scripts::of_char(c), Scripts::ARABIC, "{c:?}");
        }
    }

    /// Whether the interface font has a script depends on which font it is: answers worked out for
    /// one are dropped when another takes over, not reused (review on #768).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn name_font_cache_is_cleared_when_the_primary_face_changes() {
        let a = Some(std::sync::Arc::new(egui::FontData::from_static(b"a")));
        let b = Some(std::sync::Arc::new(egui::FontData::from_static(b"b")));
        let mut c = super::NameFonts::default();
        c.use_primary(&a);
        c.resolved.push((Scripts::THAI, None));
        c.unfound.push((Scripts::HEBREW, 0));
        c.use_primary(&a);
        assert_eq!(c.resolved.len(), 1, "the same primary keeps its answers");
        c.use_primary(&b);
        assert!(c.resolved.is_empty() && c.unfound.is_empty() && c.faces.is_empty(), "another primary starts over");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unfound_font_is_retried_after_the_font_table_changes() {
        let mut c = super::NameFonts::default();
        c.unfound.push((Scripts::THAI, 7));
        c.unfound.push((Scripts::HEBREW, 6));
        c.drop_stale_unfound(7);
        assert_eq!(c.unfound, vec![(Scripts::THAI, 7)], "a miss from the current table stays, an older one is searched again");
    }

    /// No timer and no rescan: a miss is not searched again while the font table is as it was.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unfound_font_is_not_retried_while_the_font_table_is_unchanged() {
        let primary = Some(std::sync::Arc::new(egui::FontData::from_static(b"unfound-test-primary")));
        let mut cache = super::NameFonts::default();
        cache.use_primary(&primary);
        cache.unfound.push((Scripts::THAI, 7));

        for _ in 0..2 {
            let (faces, to_load) = cache.plan_lookup(Scripts::THAI, &primary, 7);
            assert!(faces.is_empty());
            assert!(to_load.is_empty(), "no search was started");
        }

        let (_, to_load) = cache.plan_lookup(Scripts::THAI, &primary, 8);
        assert_eq!(to_load, Scripts::THAI, "a new font table starts a search");
    }

    /// A loader that panics must not leave its scripts "loading" for good (review on #768).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_dropped_font_loader_clears_loading() {
        // An unused mask bit cannot collide with another test's real font request.
        let pending = Scripts(1 << 7);
        super::name_fonts().loading |= pending;
        let r = std::panic::catch_unwind(|| {
            let _loading = super::LoadingGuard(pending, None);
            panic!("the loader died");
        });
        assert!(r.is_err());
        assert!(!super::name_fonts().loading.contains(pending));
    }

    #[test]
    fn korean_font_rejects_invalid_or_glyphless_files() {
        for bytes in [vec![], vec![0xff; 32], vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]] {
            assert!(super::korean_face(std::sync::Arc::new(bytes)).is_none());
        }
    }

    /// A Tamil font counts only when its first face has every Tamil letter the interface shows:
    /// the catalog's letters, its two-part and pre-base vowel signs and the language's own name
    /// among them.
    #[test]
    fn tamil_font_needs_every_letter_of_the_tamil_interface() {
        let letters = super::tamil_letters();
        assert!("தமிழ்".chars().chain(['ொ', 'ோ', 'ை']).all(|c| letters.contains(&c)), "{letters:?}");
        assert!(letters.iter().all(|c| ('\u{0b80}'..='\u{0bff}').contains(c)));
        for bytes in [vec![], vec![0xff; 32]] {
            assert!(cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).first().is_none_or(|f| !super::covers_tamil(f)));
        }
        if let Some(path) = super::tamil_font() {
            let face = std::fs::read(path).ok().and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next());
            assert!(face.is_some_and(|f| super::covers_tamil(&f)), "{}", path.display());
        }
    }

    /// The interface's own script leads the embedded faces it loads, and العربية adds its face.
    #[test]
    fn embedded_faces_lead_with_the_interfaces_own_script() {
        let japanese = face("BIZ UDPGothic", &["Jpan", "Latn"]);
        let chinese = face("Han Test Face", &["Hans", "Latn"]);
        let arabic = face("Noto Sans Arabic", &["Arab"]);
        let hebrew = face("Noto Sans Hebrew", &["Hebr"]);
        let georgian = face("Noto Sans Georgian", &["Geor"]);
        let faces = [&japanese, &chinese, &arabic, &hebrew, &georgian];
        // Every interface reads CJK names, so both CJK faces load, the sans-serif face first.
        // The Georgian and Hebrew faces load in every interface too: the picker shows ქართული and עברית.
        assert_eq!(families(&super::embedded_ui_faces(&faces, "en")), ["BIZ UDPGothic", "Han Test Face", "Noto Sans Georgian", "Noto Sans Hebrew"]);
        // A Chinese interface takes the Han face first: a Japanese face lacks 图 园 测.
        assert_eq!(families(&super::embedded_ui_faces(&faces, "zh")), ["Han Test Face", "BIZ UDPGothic", "Noto Sans Georgian", "Noto Sans Hebrew"]);
        // العربية adds the Arabic face, after the CJK ones egui's bundled faces have no glyphs for.
        assert_eq!(
            families(&super::embedded_ui_faces(&faces, "ar")),
            ["BIZ UDPGothic", "Han Test Face", "Noto Sans Georgian", "Noto Sans Hebrew", "Noto Sans Arabic"]
        );
        assert_eq!(families(&super::embedded_ui_faces(&faces, "he")), ["BIZ UDPGothic", "Han Test Face", "Noto Sans Georgian", "Noto Sans Hebrew"]);
        assert_eq!(families(&super::embedded_ui_faces(&faces, "ka")), ["BIZ UDPGothic", "Han Test Face", "Noto Sans Georgian", "Noto Sans Hebrew"]);
        // தமிழ் adds the Tamil face; no other interface loads it.
        let tamil = face("Noto Sans Tamil", &["Taml"]);
        let with_tamil = [&japanese, &chinese, &arabic, &georgian, &tamil];
        assert_eq!(
            families(&super::embedded_ui_faces(&with_tamil, "ta")),
            ["BIZ UDPGothic", "Han Test Face", "Noto Sans Georgian", "Noto Sans Tamil"]
        );
        for language in ["en", "ar", "he", "ka", "zh"] {
            assert!(!families(&super::embedded_ui_faces(&with_tamil, language)).contains(&"Noto Sans Tamil"), "{language}");
        }
        // Another weight is a style of a face, not an interface face of its own.
        let bold = CraftFont { family: "BIZ UDPGothic", style: "Bold", scripts: &["Jpan"], bytes: &[] };
        assert!(super::embedded_ui_faces(&[&bold], "en").is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hebrew_font_rejects_invalid_or_glyphless_files_and_keeps_usable_face() {
        let latin_only = egui::FontDefinitions::default().font_data["Hack"].font.as_ref().as_ref().to_vec();
        for bytes in [vec![], vec![0xff; 32], vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], latin_only.clone()] {
            assert!(super::hebrew_face(std::sync::Arc::new(bytes)).is_none());
        }

        let dir = std::env::temp_dir().join(format!("cadcraft-hebrew-font-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.ttf");
        let empty = dir.join("empty.ttf");
        let oversized = dir.join("oversized.ttf");
        let corrupt = dir.join("corrupt.ttf");
        let glyphless = dir.join("latin_only.ttf");
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&oversized, vec![1u8; 64]).unwrap();
        std::fs::write(&corrupt, b"not-a-ttf").unwrap();
        std::fs::write(&glyphless, &latin_only).unwrap();

        assert!(super::first_hebrew_face([missing.clone(), empty.clone(), oversized.clone(), corrupt.clone(), glyphless.clone()], 32).is_none());

        if let Some(host_face) = super::hebrew_font() {
            let valid_copy = dir.join("valid_hebrew.ttf");
            std::fs::write(&valid_copy, host_face.bytes.as_slice()).unwrap();
            let chosen = super::first_hebrew_face([missing, empty, corrupt, glyphless, valid_copy], super::MAX_UI_FONT_BYTES)
                .expect("skips invalid and glyphless files to pick the valid Hebrew copy");
            assert_eq!(chosen.index, host_face.index);
            assert!(super::covers_hebrew(&chosen));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installed_or_embedded_hebrew_font_renders_picker_label_in_english_interface() {
        if !super::can_show("he") {
            return;
        }
        let ctx = egui::Context::default();
        super::install_fonts(&ctx, "en");
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
        ctx.fonts_mut(|view| {
            for c in "עברית".chars() {
                assert!(view.has_glyph(&egui::FontId::proportional(12.0), c), "missing Hebrew glyph {c} in English interface");
            }
        });
    }

    /// What the gate asks of the table: an embedded face of the script stands in for an installed
    /// font, which the web build never has. The default (no `CRAFT_FONTS_DIR`) table answers no,
    /// leaving the installed-font answer the gate had before.
    #[test]
    fn embedded_faces_answer_for_their_scripts() {
        let faces = [face("BIZ UDPGothic", &["Jpan", "Latn"]), face("Noto Sans Arabic", &["Arab"]), face("Noto Sans Georgian", &["Geor"])];
        assert!(super::any_script(&faces, "Jpan") && super::any_script(&faces, "Arab") && super::any_script(&faces, "Geor"));
        assert!(!super::any_script(&faces, "Hans") && !super::any_script(&faces, "Hant"));
        // A `Bold`-only face is not the interface's, and a script code is matched whole.
        let bold = CraftFont { family: "Some Han Bold", style: "Bold", scripts: &["Hans"], bytes: &[] };
        assert!(!super::any_script(&[bold], "Hans") && !super::any_script(&faces, "Ara"));
        assert!(!super::embedded_script("Hans") || super::can_show("zh"));
        // ქართული rides on the embedded Georgian face alone.
        assert_eq!(super::can_show("ka"), super::embedded_script("Geor"));
        // தமிழ் takes an installed Tamil font or the embedded Tamil face.
        assert!(super::any_script(&[face("Noto Sans Tamil", &["Taml"])], "Taml") && !super::any_script(&faces, "Taml"));
        assert_eq!(super::can_show("ta"), super::tamil_font().is_some() || super::embedded_script("Taml"));
        assert!(super::can_show("en") && super::can_show("uk"));
    }

    /// With the craft-fonts Georgian face (release and web builds), every Mkhedruli letter and the
    /// picker's ქართული render in both families, in a Georgian and in an English interface.
    #[test]
    fn embedded_georgian_face_covers_the_alphabet_in_every_interface() {
        if !super::embedded_script("Geor") {
            return;
        }
        let letters: Vec<char> = ('ა'..='ჰ').chain("ქართული".chars()).collect();
        for language in ["ka", "en"] {
            let ctx = egui::Context::default();
            super::install_fonts(&ctx, language);
            let mut output = ctx.run_ui(Default::default(), |_| {});
            output.textures_delta.clear();
            ctx.fonts_mut(|view| {
                for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    for c in &letters {
                        assert!(view.has_glyph(&egui::FontId::new(12.0, family.clone()), *c), "{language}: missing Georgian glyph {c} in {family:?}");
                    }
                }
            });
        }
    }
}
