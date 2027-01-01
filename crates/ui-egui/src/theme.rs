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
        text_dim: Color32::from_rgb(0xbc, 0xc3, 0xcc),
        text_faint: Color32::from_rgb(0xad, 0xb4, 0xbe),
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

    /// A fainter `canvas_ink` for graphics aids on the drawing area (extension lines, the unit
    /// circle of SCALE's reLative option): it follows the model background like `canvas_ink`
    /// does, which `text_dim` and `text_faint` (colours for text on panels) do not.
    pub fn canvas_ink_faint(&self) -> Color32 {
        mix(self.canvas, self.canvas_ink, 0.8)
    }

    /// The ink and the fainter ink for graphics aids drawn over `surface`: the model background,
    /// or the sheet on a layout tab (as the crosshair takes its ink from the surface under it).
    pub fn aids_over(&self, surface: Color32) -> (Color32, Color32) {
        let t = self.with_model_background(surface);
        (t.canvas_ink, t.canvas_ink_faint())
    }

    /// The ink and the fainter ink for graphics aids over the grey surround of a layout tab's
    /// sheet ([`SHEET_SURROUND`], the same in both themes). The sheet's dark ink is 1.1:1 on it and
    /// the usual light ink gives the fainter one only 2.5:1, so these are white and a mix of it.
    pub fn aids_over_sheet_surround() -> (Color32, Color32) {
        (Color32::WHITE, mix(SHEET_SURROUND, Color32::WHITE, 0.75))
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

/// The grey a layout tab paints around its sheet.
pub(crate) const SHEET_SURROUND: Color32 = Color32::from_rgb(0x50, 0x57, 0x63);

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

/// Builds the interface font configuration using [`craft::ui::fonts::UiFonts`]: embeds any faces
/// from `cadcraft_fonts::CRAFT_FONTS`. Scripts no installed face covers (CJK, Arabic, Hebrew, Thai,
/// Hangul, and all Indic scripts: `Deva`, `Beng`, `Guru`, `Gujr`, `Orya`, `Taml`, `Telu`, `Knda`,
/// `Mlym`, `Sinh`) are resolved on demand from installed system fonts by [`install_fonts`], which
/// installs the [`OnDemandFonts`](craft::ui::fonts::OnDemandFonts) loader itself because it
/// builds the stack by hand ([`build_font_stack`]).
pub fn ui_fonts() -> craft::ui::fonts::UiFonts<'static> {
    static I18N_SCRIPTS: craft::ui::fonts::I18nScripts = craft::ui::fonts::I18nScripts;
    craft::ui::fonts::UiFonts::new(&I18N_SCRIPTS).craft_faces(craft_embedded_faces())
}

/// Registers the fetcher used by the web build's on-demand interface font stack
/// (`served_faces`). Call before the first frame.
#[cfg(target_arch = "wasm32")]
pub fn set_font_fetcher(fetcher: std::sync::Arc<dyn craft::ui::fonts::FontFetcher>) {
    let _ = WEB_FONT_FETCHER.set(fetcher);
}

#[cfg(target_arch = "wasm32")]
static WEB_FONT_FETCHER: std::sync::OnceLock<std::sync::Arc<dyn craft::ui::fonts::FontFetcher>> = std::sync::OnceLock::new();

fn craft_embedded_faces() -> &'static [craft::ui::fonts::EmbeddedFace] {
    static FACES: std::sync::OnceLock<Vec<craft::ui::fonts::EmbeddedFace>> = std::sync::OnceLock::new();
    FACES.get_or_init(|| {
        cadcraft_fonts::CRAFT_FONTS.iter().map(|f| craft::ui::fonts::EmbeddedFace::new(f.family, f.style, f.scripts, f.bytes)).collect()
    })
}

#[cfg(any(target_arch = "wasm32", test))]
fn web_ui_fonts<'a>(
    language: &str,
    served: &'a [craft_fonts_build::ServedFace],
    fetcher: Option<std::sync::Arc<dyn craft::ui::fonts::FontFetcher>>,
) -> craft::ui::fonts::UiFonts<'a> {
    let fonts = craft::ui::fonts::UiFonts::new(&craft::ui::fonts::I18nScripts)
        .craft_faces(craft_embedded_faces())
        .on_demand(std::sync::Arc::new(craft::ui::fonts::NoCandidates))
        .served_faces(served)
        .family(craft::ui::fonts::Family::monospace())
        .ui_language(language);
    match fetcher {
        Some(fetcher) => fonts.fetcher(fetcher),
        None => fonts,
    }
}
/// Builds the font stack with the system UI face first in Proportional when available.
/// Monospace keeps Hack first, followed by the same system face.
fn build_font_stack(language: &str) -> craft::ui::fonts::Stack {
    #[cfg(target_arch = "wasm32")]
    let stack = web_ui_fonts(language, cadcraft_fonts::SERVED_FONTS, WEB_FONT_FETCHER.get().cloned()).stack();
    #[cfg(not(target_arch = "wasm32"))]
    let stack = ui_fonts().ui_language(language).stack();
    #[cfg(not(target_arch = "wasm32"))]
    let installed_han = installed_han_face(language);
    #[cfg(target_arch = "wasm32")]
    let installed_han = None;
    finish_font_stack(stack, language, installed_han, &embedded_han_faces())
}

/// The names, in the stack, of the embedded faces that draw Han characters (the Japanese faces are
/// tagged `Jpan`, which craft-ui treats as covering Han).
fn embedded_han_faces() -> Vec<String> {
    cadcraft_fonts::CRAFT_FONTS
        .iter()
        .filter(|f| f.scripts.iter().any(|s| matches!(*s, "Jpan" | "Hans" | "Hant" | "Hant-HK")))
        .map(|f| format!("{} {}", f.family, f.style))
        .collect()
}

/// The installed Chinese face for the zh and zh-TW interfaces, none for the others: the face
/// [`cjk_face_for`] picks (the right one of a collection), read once.
#[cfg(not(target_arch = "wasm32"))]
fn installed_han_face(language: &str) -> Option<egui::FontData> {
    if !language.starts_with("zh") {
        return None;
    }
    cjk_face_for(language).map(|face| egui::FontData::from_blob(face.bytes.clone(), face.index))
}

/// The rest of [`build_font_stack`] on a stack `craft-ui` built from the embedded faces:
/// `installed_han` is the installed Chinese face for `language`, when there is one, and
/// `embedded_han` the names of the embedded faces that also draw Han. Split out so a test can give
/// it synthetic embedded and installed faces.
fn finish_font_stack(
    mut stack: craft::ui::fonts::Stack,
    language: &str,
    installed_han: Option<egui::FontData>,
    embedded_han: &[String],
) -> craft::ui::fonts::Stack {
    let defaults = craft::ui::fonts::deflated_default_definitions();
    let proportional = craft::ui::fonts::FontRef::proportional();
    let monospace = craft::ui::fonts::FontRef::monospace();

    // The Chinese interfaces draw Han with the installed Chinese face, not the embedded Japanese
    // ones: egui only asks the on-demand loader for a character no face of the chain has, and the
    // Japanese faces have most of them. It goes ahead of the first embedded face that draws Han, so
    // the Latin faces before them still draw Latin. Without an embedded Han face nothing is
    // inserted: the loader then supplies the Han characters itself.
    if language.starts_with("zh")
        && let Some(mut data) = installed_han
    {
        // Like the loader's faces: Han sits on the Latin baseline.
        data.tweak.set_baseline_fallback(true);
        for family in [&proportional, &monospace] {
            if let Some(at) = stack.chain(family).iter().position(|name| embedded_han.contains(name)) {
                stack.insert(family, at, "system-han", data.clone());
            }
        }
    }
    // Append cross-family fallbacks for shortcut symbols (⇧) and Greek (Δ).
    if let Some(hack) = defaults.font_data.get("Hack") {
        stack.insert(&monospace, 0, "Hack", (**hack).clone());
        stack.insert(&proportional, usize::MAX, "Hack", (**hack).clone());
    }
    if let Some(inter) = defaults.font_data.get("Inter-Regular") {
        stack.insert(&proportional, 0, "Inter-Regular", (**inter).clone());
        stack.insert(&monospace, usize::MAX, "Inter-Regular", (**inter).clone());
    }
    // Noto Emoji carries the pictographs `icons.rs` draws as text (✳, ❄) that the interface faces
    // lack; emoji-icon-font adds the few it doesn't have.
    for (name, emoji) in [("NotoEmoji-Regular", craft::ui::fonts::noto_emoji()), ("emoji-icon-font", craft::ui::fonts::emoji_icon_font())] {
        if let Some(emoji) = emoji {
            for family in [&proportional, &monospace] {
                stack.insert(family, usize::MAX, name, emoji.clone());
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(data) = system_ui_font(language) {
            let mono_at = stack.chain(&monospace).iter().position(|n| n == "Hack").map_or(0, |i| i + 1);
            stack.insert(&proportional, 0, "system-ui", data.clone());
            stack.insert(&monospace, mono_at, "system-ui", data);
        }
        // 日本語: an installed Japanese face (the collection face the gate checks) in every
        // interface but Chinese, so the language picker can show 日本語 and Japanese names draw.
        if !language.starts_with("zh")
            && let Some(face) = installed_japanese_face()
        {
            for family in [&proportional, &monospace] {
                stack.insert(family, usize::MAX, "system-japanese", face_font_data(face));
            }
        }
        // Select measures every language name, even while closed. Give the picker
        // the validated Arabic face in every locale, as for Hebrew below.
        if let Some(data) = arabic_font().and_then(cached_font_data) {
            for family in [&proportional, &monospace] {
                stack.insert(family, usize::MAX, "system-arabic", data.clone());
            }
        }
        // Install the validated Tamil face for `"ta"` so `can_show("ta")` and `install_fonts`
        // agree even when the only installed Tamil font (e.g. Samyak-Tamil) is not in
        // `SystemCandidates`.
        if language == "ta"
            && let Some(data) = tamil_font().and_then(cached_font_data)
        {
            for family in [&proportional, &monospace] {
                stack.insert(family, usize::MAX, "system-tamil", data.clone());
            }
        }
        // The validated Bangla face, for the same reason.
        if language == "bn"
            && let Some(data) = bangla_font().and_then(cached_font_data)
        {
            for family in [&proportional, &monospace] {
                stack.insert(family, usize::MAX, "system-bangla", data.clone());
            }
        }
        // The validated Thai face, for the same reason. Thai names in other interfaces come
        // from the on-demand loader.
        if language == "th"
            && let Some(data) = thai_font().and_then(cached_font_data)
        {
            for family in [&proportional, &monospace] {
                stack.insert(family, usize::MAX, "system-thai", data.clone());
            }
        }
        // Install the validated Hebrew face in every interface so `can_show("he")` and the
        // language picker agree even on macOS hosts where Raanana.ttc is the only Hebrew face.
        if let Some(face) = hebrew_font() {
            let data = egui::FontData::from_blob(face.bytes.clone(), face.index);
            for family in [&proportional, &monospace] {
                stack.insert(family, usize::MAX, "system-hebrew", data.clone());
            }
        }
    }
    // craft-ui draws titles, headings and strong text in its semibold family when the stack has
    // one. Give that family the finished Proportional chain, so those roles keep the interface
    // face and the system fallbacks added above.
    let semibold = craft::ui::fonts::FontRef::named(craft::ui::fonts::SEMIBOLD);
    let chain = stack.chain(&proportional).to_vec();
    for name in stack.chain(&semibold).to_vec() {
        if !chain.contains(&name) {
            stack.remove(&name);
        }
    }
    let faces = stack.flat_definitions();
    for (index, name) in chain.iter().enumerate() {
        if let Some(data) = faces.font_data.get(name) {
            stack.insert(&semibold, index, name, (**data).clone());
        }
    }
    stack
}

/// Installs the interface font stack for `language` onto `ctx`.
///
/// Uses [`ui_fonts`] for bundled and embedded fallbacks. Scripts missing from the installed stack,
/// including the Indic scripts `Deva`, `Beng`, `Guru`, `Gujr`, `Orya`, `Taml`, `Telu`, `Knda`,
/// `Mlym` and `Sinh`, load on demand from system fonts on native.
pub fn install_fonts(ctx: &egui::Context, language: &str) {
    crate::mtext_editor::install_diameter_glyph(ctx);
    build_font_stack(language).install(ctx);
    #[cfg(not(target_arch = "wasm32"))]
    let candidates: std::sync::Arc<dyn craft::ui::fonts::FontCandidates> = std::sync::Arc::new(craft::ui::fonts::SystemCandidates);
    #[cfg(target_arch = "wasm32")]
    let candidates: std::sync::Arc<dyn craft::ui::fonts::FontCandidates> = std::sync::Arc::new(craft::ui::fonts::NoCandidates);
    craft::ui::fonts::OnDemandFonts::new(candidates, craft::ui::fonts::han_for_locale(language, None)).install(ctx);
}

#[cfg(not(target_arch = "wasm32"))]
fn system_ui_font(language: &str) -> Option<egui::FontData> {
    if language == "vi" {
        vietnamese_font().and_then(cached_font_data)
    } else {
        installed(system_ui_candidates()).find_map(|path| cached_font_data(&path))
    }
}

/// The face data of the font file at `path`, read once: [`install_fonts`] runs on the UI thread at
/// every language or font-table change, and must not read the same font files again each time.
#[cfg(not(target_arch = "wasm32"))]
fn cached_font_data(path: &std::path::Path) -> Option<egui::FontData> {
    type Cache = std::collections::HashMap<std::path::PathBuf, Option<std::sync::Arc<Vec<u8>>>>;
    static READ: std::sync::Mutex<Option<Cache>> = std::sync::Mutex::new(None);
    let mut read = READ.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let bytes = read
        .get_or_insert_with(Cache::new)
        .entry(path.to_path_buf())
        .or_insert_with(|| read_capped(path, MAX_UI_FONT_BYTES).map(std::sync::Arc::new))
        .clone()?;
    Some(egui::FontData::from_blob(bytes, 0))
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
    installed_with(candidates, cadcraft_fonts::ttf::installed_font_path)
}

/// [`installed`], with `by_stem` answering where a font file with a stem is (the font database
/// there; a test gives its own folder).
#[cfg(not(target_arch = "wasm32"))]
fn installed_with<'a>(
    candidates: &'a [&'a str],
    by_stem: impl Fn(&str) -> Option<std::path::PathBuf> + 'a,
) -> impl Iterator<Item = std::path::PathBuf> + 'a {
    // The usual places first: the font database is only asked when a caller needs more than they
    // hold, because its first use walks every font directory on the machine.
    let direct = candidates.iter().map(std::path::PathBuf::from).filter(|p| p.is_file());
    let mut seen: Vec<std::path::PathBuf> = Vec::new();
    let elsewhere = candidates.iter().filter_map(|c| std::path::Path::new(c).file_stem()?.to_str()).filter_map(by_stem).filter(move |p| {
        !candidates.iter().any(|c| std::path::Path::new(c) == p) && !seen.contains(p) && {
            seen.push(p.clone());
            true
        }
    });
    direct.chain(elsewhere)
}

/// Installed-font candidates with Chinese characters, in preference order for the interface's
/// script: a Traditional Chinese interface takes the Traditional faces first (JhengHei before
/// YaHei, the TC OTF before the SC one), with the Simplified faces after them as fallbacks, so
/// a system with only one script still shows Chinese. Every other interface keeps the original
/// Simplified candidate list unchanged — but note the face taken from a collection on that list
/// does change (see [`cjk_face_index`]): on Linux, `NotoSansCJK-Regular.ttc` now yields its SC
/// face instead of index 0's JP face. That is a deliberate improvement (Simplified glyph shapes
/// for a Simplified interface), not an accident of the Traditional support.
#[cfg(not(target_arch = "wasm32"))]
fn cjk_candidates(traditional: bool) -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        if traditional {
            &[
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/Hiragino Sans CNS.ttc",
                "/System/Library/Fonts/STHeiti Light.ttc",
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
            ]
        } else {
            &["/System/Library/Fonts/PingFang.ttc", "/System/Library/Fonts/STHeiti Light.ttc", "/System/Library/Fonts/Hiragino Sans GB.ttc"]
        }
    } else if cfg!(windows) {
        if traditional {
            &[
                // Microsoft JhengHei / MingLiU: the Traditional Chinese faces on a Taiwan
                // Windows install, ahead of YaHei / SimSun when both are present.
                "C:\\Windows\\Fonts\\msjh.ttc",
                "C:\\Windows\\Fonts\\msjh.ttf",
                "C:\\Windows\\Fonts\\mingliu.ttc",
                "C:\\Windows\\Fonts\\msyh.ttc",
                "C:\\Windows\\Fonts\\msyh.ttf",
                "C:\\Windows\\Fonts\\simsun.ttc",
            ]
        } else {
            &["C:\\Windows\\Fonts\\msyh.ttc", "C:\\Windows\\Fonts\\msyh.ttf", "C:\\Windows\\Fonts\\simsun.ttc"]
        }
    } else if traditional {
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJKtc-Regular.otf",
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
    }
}

/// Which face of a CJK collection serves the interface script, by name: a collection such as
/// NotoSansCJK-Regular.ttc holds JP/KR/SC/TC/HK faces and PingFang.ttc SC/TC/HK, so index 0 is
/// another region's glyph shapes. `names` holds every name record of each face
/// ([`cadcraft_fonts::ttf::Face::family_names`]), and all of them are matched: a face localises
/// its name, so Microsoft JhengHei's first record reads 微軟正黑體 and only a later one
/// "Microsoft JhengHei" — matching the first record alone would miss it. Names are compared
/// normalised (lowercase, spaces/hyphens/underscores removed), so raw and pre-normalised
/// records both work. `None` when no face names the script (a plain font file, or a collection
/// of one script), leaving the first face.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn cjk_face_index(names: &[Vec<String>], traditional: bool) -> Option<usize> {
    let markers: &[&str] = if traditional {
        &["cjktc", "sanstc", "cns", "jhenghei", "mingliu", "pingfangtc", "heititc", "微軟正黑體", "細明體"]
    } else {
        &["cjksc", "sanssc", "sansgb", "yahei", "simsun", "pingfangsc", "heitisc", "微軟雅黑", "宋体"]
    };
    let norm = |s: &str| s.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).flat_map(char::to_lowercase).collect::<String>();
    names.iter().position(|face| face.iter().any(|name| markers.iter().any(|m| norm(name).contains(m))))
}

/// The face of a CJK font file for the interface script ([`cjk_face_index`]), else its first.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn cjk_face(bytes: std::sync::Arc<Vec<u8>>, traditional: bool) -> Option<cadcraft_fonts::ttf::Face> {
    let faces = cadcraft_fonts::ttf::faces(&bytes);
    let names: Vec<Vec<String>> = faces.iter().map(|f| f.family_names()).collect();
    let index = cjk_face_index(&names, traditional).unwrap_or(0);
    faces.into_iter().nth(index)
}

/// An installed face with Chinese characters for `language`'s script: the Traditional Chinese
/// interface prefers Traditional faces ([`cjk_candidates`]) and, inside a collection, the
/// Traditional regional face. Fonts are never bundled (only looked for where the OS or common
/// packages put them). Each script's answer is checked once and cached, so capability checks
/// and `install_fonts` observe the same face.
pub fn cjk_face_for(language: &str) -> Option<&'static cadcraft_fonts::ttf::Face> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static SIMPLIFIED: std::sync::OnceLock<Option<cadcraft_fonts::ttf::Face>> = std::sync::OnceLock::new();
        static TRADITIONAL: std::sync::OnceLock<Option<cadcraft_fonts::ttf::Face>> = std::sync::OnceLock::new();
        let traditional = language == "zh-TW";
        let found = if traditional { &TRADITIONAL } else { &SIMPLIFIED };
        found
            .get_or_init(|| {
                installed(cjk_candidates(traditional))
                    .find_map(|p| read_capped(&p, MAX_UI_FONT_BYTES).and_then(|bytes| cjk_face(std::sync::Arc::new(bytes), traditional)))
            })
            .as_ref()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = language;
        None
    }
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

/// An installed font with the Tamil letters, for the தமிழ் interface; fonts are never bundled.
/// It is looked for where the OS or common packages put fonts, then wherever the system keeps
/// them (`installed`: NixOS, Guix, Flatpak). The file's first face, the one egui uses, must have
/// every Tamil letter the interface shows. Checked once.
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
                find_tamil_font(candidates, cadcraft_fonts::ttf::installed_font_path, cadcraft_fonts::ttf::installed_font_files)
            })
            .as_deref()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// The first of `candidates` ([`installed_with`], `by_stem` answering where a font file with a
/// stem is) whose face 0, the one egui loads, has every Tamil letter the interface shows. When
/// none has, the other files with a candidate's stem (`same_stem`) are tried: the font table keeps
/// one file per stem, and another in a second font folder may have the letters the first lacks.
#[cfg(not(target_arch = "wasm32"))]
fn find_tamil_font(
    candidates: &[&str],
    by_stem: impl Fn(&str) -> Option<std::path::PathBuf>,
    same_stem: impl FnOnce(&[&str]) -> Vec<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    // `faces` skips collection faces it can't read, so the first face it returns counts only when
    // it is face 0.
    let covers = |p: &std::path::Path| {
        read_capped(p, MAX_UI_FONT_BYTES)
            .and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next())
            .filter(|face| face.index == 0)
            .is_some_and(|face| covers_tamil(&face))
    };
    let mut tried = Vec::new();
    for p in installed_with(candidates, by_stem) {
        if covers(&p) {
            return Some(p);
        }
        tried.push(p);
    }
    let stems: Vec<&str> = candidates.iter().filter_map(|c| std::path::Path::new(c).file_stem()?.to_str()).collect();
    same_stem(&stems).into_iter().filter(|p| !tried.contains(p)).find(|p| covers(p))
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

/// The Bangla letters the Bangla interface shows: its catalog, its own name and the danda (।),
/// which Unicode keeps in the Devanagari block.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn bangla_letters() -> &'static std::collections::BTreeSet<char> {
    static LETTERS: std::sync::OnceLock<std::collections::BTreeSet<char>> = std::sync::OnceLock::new();
    LETTERS.get_or_init(|| {
        include_str!("i18n/bn.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split('\t').nth(2))
            .flat_map(str::chars)
            .chain("বাংলা".chars())
            .filter(|c| ('\u{0980}'..='\u{09ff}').contains(c) || *c == '।')
            .collect()
    })
}

/// Whether `face` has every Bangla letter the Bangla interface shows (rejects malformed fonts and
/// faces without Bangla).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn covers_bangla(face: &cadcraft_fonts::ttf::Face) -> bool {
    bangla_letters().iter().all(|c| face.has_glyph(*c))
}

/// An installed font with the Bangla letters, for the বাংলা interface, checked as [`tamil_font`] is
/// and looked for wherever the system keeps its fonts, the user's own included. Checked once.
pub fn bangla_font() -> Option<&'static std::path::Path> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FOUND: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                let candidates: &[&str] = if cfg!(target_os = "macos") {
                    &[
                        "/System/Library/Fonts/KohinoorBangla.ttc",
                        "/System/Library/Fonts/Supplemental/Bangla Sangam MN.ttc",
                        "/System/Library/Fonts/Supplemental/Bangla MN.ttc",
                    ]
                } else if cfg!(windows) {
                    &["C:\\Windows\\Fonts\\Nirmala.ttc", "C:\\Windows\\Fonts\\Nirmala.ttf", "C:\\Windows\\Fonts\\vrinda.ttf"]
                } else {
                    &[
                        "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
                        "/usr/share/fonts/noto/NotoSansBengali-Regular.ttf",
                        "/usr/share/fonts/google-noto/NotoSansBengali-Regular.ttf",
                        "/usr/share/fonts/google-noto-vf/NotoSansBengali[wght].ttf",
                        "/usr/share/fonts/truetype/noto/NotoSansBengaliUI-Regular.ttf",
                        "/usr/share/fonts/truetype/lohit-bengali/Lohit-Bengali.ttf",
                        "/usr/share/fonts/lohit-bengali/Lohit-Bengali.ttf",
                    ]
                };
                let covers = |p: &std::path::Path| {
                    read_capped(p, MAX_UI_FONT_BYTES)
                        .and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next())
                        .is_some_and(|face| covers_bangla(&face))
                };
                installed(candidates).find(|p| covers(p))
            })
            .as_deref()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// Whether the interface in `language` shows the Bangla letters (বাংলা in the language picker): only
/// the Bangla interface loads a Bangla font, so only it does.
pub fn shows_bangla(language: &str) -> bool {
    language == "bn" && can_show("bn")
}

/// The Thai letters, vowels and tone marks the Thai interface shows: its catalog and its own name.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn thai_letters() -> &'static std::collections::BTreeSet<char> {
    static LETTERS: std::sync::OnceLock<std::collections::BTreeSet<char>> = std::sync::OnceLock::new();
    LETTERS.get_or_init(|| {
        include_str!("i18n/th.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split('\t').nth(2))
            .flat_map(str::chars)
            .chain("ไทย".chars())
            .filter(|c| ('\u{0e00}'..='\u{0e7f}').contains(c))
            .collect()
    })
}

/// Whether `face` has every Thai character the Thai interface shows (rejects malformed fonts and
/// faces without Thai, such as a Latin-only file at a Thai font's usual path).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn covers_thai(face: &cadcraft_fonts::ttf::Face) -> bool {
    thai_letters().iter().all(|c| face.has_glyph(*c))
}

/// An installed font with the Thai letters, for the ไทย interface, checked as [`bangla_font`] is.
/// Checked once.
pub fn thai_font() -> Option<&'static std::path::Path> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FOUND: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                let candidates: &[&str] = if cfg!(target_os = "macos") {
                    &[
                        "/System/Library/Fonts/Supplemental/Thonburi.ttc",
                        "/System/Library/Fonts/Thonburi.ttc",
                        "/System/Library/Fonts/Supplemental/Ayuthaya.ttf",
                    ]
                } else if cfg!(windows) {
                    &["C:\\Windows\\Fonts\\LeelawUI.ttf", "C:\\Windows\\Fonts\\leelawad.ttf", "C:\\Windows\\Fonts\\tahoma.ttf"]
                } else {
                    &[
                        "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
                        "/usr/share/fonts/noto/NotoSansThai-Regular.ttf",
                        "/usr/share/fonts/google-noto/NotoSansThai-Regular.ttf",
                        "/usr/share/fonts/google-noto-vf/NotoSansThai[wdth,wght].ttf",
                        "/usr/share/fonts/truetype/tlwg/Loma.ttf",
                        "/usr/share/fonts/truetype/tlwg/Garuda.ttf",
                    ]
                };
                let covers = |p: &std::path::Path| {
                    read_capped(p, MAX_UI_FONT_BYTES)
                        .and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next())
                        .is_some_and(|face| covers_thai(&face))
                };
                installed(candidates).find(|p| covers(p))
            })
            .as_deref()
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// Whether the interface in `language` shows the Thai letters (ไทย in the language picker): only
/// the Thai interface loads the validated Thai font, so only it does.
pub fn shows_thai(language: &str) -> bool {
    language == "th" && can_show("th")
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

/// Whether an installed CJK face ([`cjk_face_for`], either script's) or an embedded CJK face
/// already shows Hangul (Noto
/// Sans CJK, Microsoft YaHei, PingFang do). Only asked about Korean, so other interfaces never read
/// the font. Checked once.
pub fn cjk_covers_hangul() -> bool {
    static COVERS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COVERS.get_or_init(|| {
        // The faces egui loads for Chinese, either script's: a system whose only CJK font is a
        // Traditional one (JhengHei) covers Hangul just as a Simplified one does, and the
        // regional face of a collection is the one that will actually render.
        if ["zh", "zh-TW"].iter().any(|language| cjk_face_for(language).is_some_and(covers_hangul)) {
            return true;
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

/// egui font data for `face`, with its collection index: without the index egui draws face 0,
/// which need not be the face the gate checked.
fn face_font_data(face: &cadcraft_fonts::ttf::Face) -> egui::FontData {
    let mut data = egui::FontData::from_owned(face.bytes.as_ref().clone());
    data.index = face.index;
    data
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

/// Whether the CJK faces [`install_fonts`] loads in every language already show Japanese
/// (Noto Sans CJK's first face is Japanese; PingFang and Microsoft YaHei carry kana too). Only
/// asked about Japanese, so other interfaces never read the font twice. Checked once.
pub fn cjk_covers_japanese() -> bool {
    static COVERS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COVERS.get_or_init(|| {
        // The faces egui loads for Chinese, either script's: a system whose only CJK font is a
        // Traditional one covers Japanese just as a Simplified one does, and the regional face
        // of a collection is the one that will actually render.
        if ["zh", "zh-TW"].iter().any(|language| cjk_face_for(language).is_some_and(covers_japanese)) {
            return true;
        }
        cadcraft_fonts::CRAFT_FONTS
            .iter()
            .filter(|f| f.style == "Regular" && f.scripts.iter().any(|s| matches!(*s, "Jpan" | "Hans" | "Hant")))
            .any(|f| first_japanese_face(std::sync::Arc::new(f.bytes.to_vec())).is_some())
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
/// ([`tamil_font`]) or the embedded Tamil face,
/// বাংলা an installed Bangla font ([`bangla_font`]) or the embedded Bangla face, and ไทย an
/// installed Thai font ([`thai_font`]) or the embedded Thai face.
pub fn can_show(language: &str) -> bool {
    match language {
        "ko" => shows_hangul("ko"),
        "ja" => shows_japanese("ja"),
        "vi" => vietnamese_font().is_some(),
        "ar" => arabic_font().is_some() || embedded_script("Arab"),
        "he" => hebrew_font().is_some() || embedded_script("Hebr"),
        "ka" => embedded_script("Geor"),
        "ta" => tamil_font().is_some() || embedded_script("Taml"),
        "bn" => bangla_font().is_some() || embedded_script("Beng"),
        "th" => thai_font().is_some() || embedded_script("Thai"),
        // Traditional Chinese needs a Hant face (or an installed CJK font, which covers
        // both scripts); a Hans-only embedded face lacks Traditional-only glyphs.
        "zh-TW" => cjk_face_for("zh-TW").is_some() || embedded_script("Hant"),
        l if l.starts_with("zh") => cjk_face_for(l).is_some() || embedded_script("Hans") || embedded_script("Hant"),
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

// The synthetic TrueType file the render and PDF tests build too: the fonts layer's test-only
// helper, inlined rather than published or depended on.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../fonts/tests/support/sfnt.rs"]
mod sfnt_support;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod sfnt {
    pub use super::sfnt_support::*;
}

#[cfg(test)]
mod tests {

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

    /// WCAG 2.x contrast ratio of two opaque colours (1 to 21).
    fn contrast(a: egui::Color32, b: egui::Color32) -> f64 {
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        let lum = |c: egui::Color32| 0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b());
        let (hi, lo) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (hi + 0.05) / (lo + 0.05)
    }

    /// The text colours of the dark theme read at WCAG AA (4.5:1 for normal text) on the six
    /// surfaces below: the panels, chrome, fields and lists (#4170). The dim and faint colours
    /// stay below the main one, so the hierarchy remains.
    #[test]
    fn dark_theme_text_reads_at_aa_on_its_surfaces() {
        let t = super::Tokens::DARK;
        let surfaces = [
            ("panel", t.panel),
            ("chrome", t.chrome),
            ("chrome_dark", t.chrome_dark),
            ("field", t.field),
            ("list_bg", t.list_bg),
            ("list_row", t.list_row),
        ];
        let texts = [("text", t.text), ("text_dim", t.text_dim), ("text_faint", t.text_faint), ("warn", t.warn), ("cmd_keyword", t.cmd_keyword)];
        let mut failing = Vec::new();
        for (tn, tc) in texts {
            for (sn, sc) in surfaces {
                let ratio = contrast(tc, sc);
                if ratio < 4.5 {
                    failing.push(format!("{tn} on {sn}: {ratio:.2}:1"));
                }
            }
        }
        assert!(failing.is_empty(), "below 4.5:1: {failing:?}");
        let on_panel = |c| contrast(c, t.panel);
        assert!(on_panel(t.text) > on_panel(t.text_dim) && on_panel(t.text_dim) > on_panel(t.text_faint), "text, dim and faint stay in that order");
    }

    /// The numbers on the MTEXT editor's ruler are 8 pt text on `control`. `text_faint` reads
    /// about 3.3:1 there in the dark theme, so the ruler draws them in `text` (#4170).
    #[test]
    fn ruler_labels_read_at_aa_on_control() {
        for (name, t) in [("dark", super::Tokens::DARK), ("light", super::Tokens::LIGHT)] {
            let ratio = contrast(t.text, t.control);
            assert!(ratio >= 4.5, "{name}: text on control is {ratio:.2}:1");
        }
    }

    /// Graphics aids drawn straight on the drawing area (grip dimension lines, extension lines,
    /// the unit circle of SCALE's reLative option) keep 3:1 over the surface under them: the
    /// theme's own model background, a white and a black model background, the sheet of a
    /// layout tab and the grey around it (its own pair), in both themes. The dark theme's panel
    /// text tokens (`text_dim`, `text_faint`) do not on a white surface. Mid-grey backgrounds are
    /// not covered: `canvas_ink` itself is near 2:1 there.
    #[test]
    fn drawing_area_aids_keep_graphic_contrast_on_default_white_and_black_backgrounds_and_the_sheet() {
        for (name, base) in [("dark", super::Tokens::DARK), ("light", super::Tokens::LIGHT)] {
            let surfaces = [("default", base.canvas), ("white", egui::Color32::WHITE), ("black", egui::Color32::BLACK), ("sheet", base.paper)];
            for (surface_name, surface) in surfaces {
                let (ink, faint) = base.aids_over(surface);
                for (inkname, c) in [("ink", ink), ("faint", faint)] {
                    let ratio = contrast(c, surface);
                    assert!(ratio >= 3.0, "{name} theme over {surface_name}: {inkname} is {ratio:.2}:1");
                }
                assert!(contrast(ink, surface) > contrast(faint, surface), "{name}/{surface_name}: faint stays fainter");
            }
            // The grey around a layout tab's sheet has its own pair.
            let (ink, faint) = super::Tokens::aids_over_sheet_surround();
            for (inkname, c) in [("ink", ink), ("faint", faint)] {
                let ratio = contrast(c, super::SHEET_SURROUND);
                assert!(ratio >= 3.0, "{name} theme over the sheet surround: {inkname} is {ratio:.2}:1");
            }
            assert!(contrast(ink, super::SHEET_SURROUND) > contrast(faint, super::SHEET_SURROUND));
        }
    }

    /// COMPARE dims the whole view by painting the canvas colour at three quarters opacity over
    /// it, the sheet and the grey around it included. The aids drawn over it (as on a drawing area
    /// with no sheet) read at least as well as the colours they had before #4170 (`text_dim` and
    /// `text_faint` of each theme), over the theme's default drawing area dimmed over the sheet
    /// and over the grey around it.
    #[test]
    fn aids_over_a_dimmed_comparison_view_are_no_worse_than_the_colours_they_had() {
        let dim = |c: egui::Color32, under: egui::Color32| {
            let m = |a: u8, b: u8| (f32::from(a) * 0.75 + f32::from(b) * 0.25).round() as u8;
            egui::Color32::from_rgb(m(c.r(), under.r()), m(c.g(), under.g()), m(c.b(), under.b()))
        };
        let rgb = egui::Color32::from_rgb;
        // The theme's text_dim and text_faint before #4170.
        for (name, base, old_ink, old_faint) in [
            ("dark", super::Tokens::DARK, rgb(0xa3, 0xaa, 0xb4), rgb(0x87, 0x8d, 0x96)),
            ("light", super::Tokens::LIGHT, rgb(0x47, 0x50, 0x5c), rgb(0x62, 0x6a, 0x76)),
        ] {
            let (ink, faint) = base.aids_over(base.canvas);
            for (under_name, under) in [("sheet", base.paper), ("surround", super::SHEET_SURROUND)] {
                let d = dim(base.canvas, under);
                assert!(contrast(ink, d) >= contrast(old_ink, d), "{name}/{under_name}: ink {:.2} vs {:.2}", contrast(ink, d), contrast(old_ink, d));
                assert!(
                    contrast(faint, d) >= contrast(old_faint, d),
                    "{name}/{under_name}: faint {:.2} vs {:.2}",
                    contrast(faint, d),
                    contrast(old_faint, d)
                );
            }
        }
    }

    use cadcraft_fonts::CraftFont;

    /// A face shaped like `build.rs` writes them, with no font file (as in `cadcraft-fonts`).
    fn face(family: &'static str, scripts: &'static [&'static str]) -> CraftFont {
        CraftFont { family, style: "Regular", scripts, bytes: &[] }
    }

    const INDIC_SCRIPTS: [(&str, &str); 10] = [
        ("Deva", "हिन्दी"),
        ("Beng", "বাংলা"),
        ("Guru", "ਪੰਜਾਬੀ"),
        ("Gujr", "ગુજરાતી"),
        ("Orya", "ଓଡ଼ିଆ"),
        ("Taml", "தமிழ்"),
        ("Telu", "తెలుగు"),
        ("Knda", "ಕನ್ನಡ"),
        ("Mlym", "മലയാളം"),
        ("Sinh", "සිංහල"),
    ];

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

    /// The stack the app installs covers an Indic script exactly when a face this build embedded
    /// from craft-fonts (`CRAFT_FONTS_DIR`) carries it; without one, the script is missing from
    /// the stack itself and only the on-demand loader can supply it. Asserts for each of the 10
    /// scripts in either build, whatever fonts the host has.
    #[test]
    fn indic_scripts_covered_when_embedded_in_craft_fonts() {
        use craft::ui::fonts::{FontRef, Sample, missing_glyphs};

        let stack = super::build_font_stack("en");
        let family = FontRef::proportional();
        for (script, sample) in INDIC_SCRIPTS {
            let missing = missing_glyphs(&stack, &family, [Sample::new("en", script, sample)], false);
            assert_eq!(missing.is_empty(), super::embedded_script(script), "{script}: missing {missing:?}");
        }
    }

    /// With a font for an Indic script installed on the host, drawing text in that script after
    /// [`super::install_fonts`] loads it on demand (`SystemCandidates`). Scripts the host has no
    /// font for are skipped: the test above covers the stack without one.
    #[test]
    fn indic_scripts_fall_back_uniformly_without_craft_fonts() {
        use craft::ui::fonts::{FontCandidates as _, SystemCandidates};

        for (script, sample) in INDIC_SCRIPTS {
            let has_installed = SystemCandidates.files(script, None).into_iter().filter_map(|p| std::fs::read(p).ok()).any(|bytes| {
                let mut chars = sample.chars();
                let Some(first) = chars.next() else { return false };
                let Some(face_idx) = SystemCandidates.covers(&bytes, first) else { return false };
                chars.all(|c| SystemCandidates.covers(&bytes, c) == Some(face_idx))
            });
            if !has_installed {
                continue;
            }
            let ctx = egui::Context::default();
            crate::framework::install_headless(&ctx);
            super::install_fonts(&ctx, "en");
            for _ in 0..3 {
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    ui.label(sample);
                });
                out.textures_delta.clear();
            }
            ctx.fonts_mut(|view| {
                for c in sample.chars() {
                    assert!(view.has_glyph(&egui::FontId::proportional(12.0), c), "missing {script} glyph {c} after on-demand load");
                }
            });
        }
    }

    #[test]
    fn korean_font_rejects_invalid_or_glyphless_files() {
        for bytes in [vec![], vec![0xff; 32], vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]] {
            assert!(super::korean_face(std::sync::Arc::new(bytes)).is_none());
        }
    }

    /// A Bangla font counts only when its first face has every letter the interface shows, the
    /// danda and the nukta (য়, ড়) among them.
    #[test]
    fn bangla_font_needs_every_letter_of_the_bangla_interface() {
        let letters = super::bangla_letters();
        assert!("বাংলা".chars().chain(['্', '়', '।']).all(|c| letters.contains(&c)), "{letters:?}");
        for bytes in [vec![], vec![0xff; 32]] {
            assert!(cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).first().is_none_or(|f| !super::covers_bangla(f)));
        }
        if let Some(path) = super::bangla_font() {
            let face = std::fs::read(path).ok().and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next());
            assert!(face.is_some_and(|f| super::covers_bangla(&f)), "{}", path.display());
        }
    }

    /// A Thai font counts only when its first face has every letter the interface shows: the
    /// catalog's consonants, vowels and tone marks and the language's own name among them.
    #[test]
    fn thai_font_needs_every_letter_of_the_thai_interface() {
        let letters = super::thai_letters();
        assert!("ไทย".chars().chain(['ก', '้', 'ำ']).all(|c| letters.contains(&c)), "{letters:?}");
        for bytes in [vec![], vec![0xff; 32]] {
            assert!(cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).first().is_none_or(|f| !super::covers_thai(f)));
        }
        if let Some(path) = super::thai_font() {
            let face = std::fs::read(path).ok().and_then(|bytes| cadcraft_fonts::ttf::faces(&std::sync::Arc::new(bytes)).into_iter().next());
            assert!(face.is_some_and(|f| super::covers_thai(&f)), "{}", path.display());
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

    /// A font file whose one face maps the characters `first..=last` to glyphs, a square each.
    #[cfg(not(target_arch = "wasm32"))]
    fn font_for(first: char, last: char) -> Vec<u8> {
        use super::sfnt;
        let (first, last) = (u32::from(first), u32::from(last));
        let glyphs: Vec<sfnt::Glyph> =
            std::iter::once(sfnt::notdef()).chain((first..=last).map(|_| sfnt::glyph(&[vec![(100, 0), (600, 0), (600, 500), (100, 500)]]))).collect();
        sfnt::bytes(&sfnt::Sfnt {
            glyphs: &glyphs,
            cmap: &[(first as u16, last as u16, (1 - first as i32) as i16)], // first → glyph 1, and on
            advance: 700,
            lsb: 100,
            metrics: glyphs.len(),
            fs_type: 0,
            ink_box: [100, 0, 600, 500],
            family: None,
        })
    }

    /// A Tamil font away from the fixed paths (a NixOS store, a Flatpak sandbox, a user's font
    /// folder) is found by its file name, and loads with every Tamil letter the interface shows; a
    /// font found the same way without them is passed over.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_tamil_font_away_from_the_fixed_paths_is_found_and_loads() {
        let dir = std::env::temp_dir().join(format!("cadcraft-tamil-font-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (latin, tamil) = (dir.join("CadcraftLatinTestFont.ttf"), dir.join("CadcraftTamilTestFont.ttf"));
        std::fs::write(&latin, font_for('A', 'Z')).unwrap();
        std::fs::write(&tamil, font_for('\u{0b80}', '\u{0bff}')).unwrap();
        // Neither file is at its fixed path; `dir` stands for wherever the system keeps fonts.
        let candidates = ["/nonexistent/fonts/CadcraftLatinTestFont.ttf", "/nonexistent/fonts/CadcraftTamilTestFont.ttf"];
        let by_stem = |stem: &str| Some(dir.join(format!("{stem}.ttf"))).filter(|p| p.is_file());
        let found = super::find_tamil_font(&candidates, by_stem, |_: &[&str]| Vec::new());
        let bytes = found.as_deref().and_then(|p| super::read_capped(p, super::MAX_UI_FONT_BYTES));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, Some(tamil));
        // Loaded as `install_fonts` loads it, face 0 of the file after egui's own faces.
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("tamil".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes.unwrap())));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.get_mut(&family).unwrap().push("tamil".into());
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
        let missing: Vec<char> = ctx.fonts_mut(|view| {
            let chars = view.characters(&egui::FontFamily::Proportional);
            super::tamil_letters().iter().copied().filter(|c| !chars.contains_key(c)).collect()
        });
        assert!(missing.is_empty(), "Tamil letters egui didn't load: {missing:?}");
    }

    /// The font table keeps one file per stem. When that file lacks the Tamil letters, another
    /// installed file with the same name, in a second font folder, is tried.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_second_file_with_the_same_name_is_tried_when_the_first_lacks_tamil() {
        let dir = std::env::temp_dir().join(format!("cadcraft-tamil-same-name-{}", std::process::id()));
        let (first, second) = (dir.join("a").join("CadcraftTamilTestFont.ttf"), dir.join("b").join("CadcraftTamilTestFont.ttf"));
        for (file, (from, to)) in [(&first, ('A', 'Z')), (&second, ('\u{0b80}', '\u{0bff}'))] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, font_for(from, to)).unwrap();
        }
        let candidates = ["/nonexistent/fonts/CadcraftTamilTestFont.ttf"];
        let found = super::find_tamil_font(&candidates, |_: &str| Some(first.clone()), |_: &[&str]| vec![first.clone(), second.clone()]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, Some(second));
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
        crate::framework::install_headless(&ctx);
        super::install_fonts(&ctx, "en");
        for _ in 0..3 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                ui.label("עברית");
            });
            output.textures_delta.clear();
        }
        ctx.fonts_mut(|view| {
            for c in "עברית".chars() {
                assert!(view.has_glyph(&egui::FontId::proportional(12.0), c), "missing Hebrew glyph {c} in English interface");
            }
        });
    }

    /// The installed CJK candidates lead with the interface script's faces: Traditional prefers
    /// JhengHei / the TC OTF and keeps the Simplified faces as fallbacks, while the Simplified
    /// list is the original one, with no Traditional-only files added.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cjk_candidates_prefer_the_interface_script() {
        let position = |candidates: &[&str], needle: &str| candidates.iter().position(|c| c.contains(needle));
        let (traditional, simplified) = (super::cjk_candidates(true), super::cjk_candidates(false));
        if cfg!(windows) {
            assert!(position(traditional, "msjh") < position(traditional, "msyh"));
            assert!(position(simplified, "msyh").is_some() && position(simplified, "msjh").is_none());
        } else if cfg!(target_os = "macos") {
            assert!(position(traditional, "CNS") < position(traditional, "GB"));
            assert!(position(simplified, "GB").is_some() && position(simplified, "CNS").is_none());
        } else {
            assert!(position(traditional, "CJKtc") < position(traditional, "CJKsc"));
            assert!(position(simplified, "CJKsc").is_some() && position(simplified, "CJKtc").is_none());
        }
    }

    /// Inside a CJK collection the interface script's regional face is picked by name, not
    /// index 0 (JP in NotoSansCJK-Regular.ttc); a file naming no region keeps its first face.
    /// Every name record of a face is matched, not just the first: Microsoft JhengHei's first
    /// record reads 微軟正黑體, and only a later one carries the Latin marker.
    #[test]
    fn cjk_face_index_picks_the_regional_face() {
        let faces = |names: &[&[&str]]| names.iter().map(|face| face.iter().map(|n| n.to_string()).collect::<Vec<_>>()).collect::<Vec<_>>();
        let noto = faces(&[&["Noto Sans CJK JP"], &["Noto Sans CJK KR"], &["Noto Sans CJK SC"], &["Noto Sans CJK TC"], &["Noto Sans CJK HK"]]);
        assert_eq!(super::cjk_face_index(&noto, true), Some(3));
        assert_eq!(super::cjk_face_index(&noto, false), Some(2));
        let pingfang = faces(&[&["PingFang SC"], &["PingFang TC"], &["PingFang HK"]]);
        assert_eq!(super::cjk_face_index(&pingfang, true), Some(1));
        assert_eq!(super::cjk_face_index(&pingfang, false), Some(0));
        // msjh.ttc-style records: the localised name first, the Latin name after it. The
        // Traditional face is found through its later record (and its Chinese one), the
        // Simplified face likewise, and neither script claims the other's face.
        let microsoft = faces(&[&["微軟雅黑", "Microsoft YaHei"], &["微軟正黑體", "Microsoft JhengHei"]]);
        assert_eq!(super::cjk_face_index(&microsoft, true), Some(1));
        assert_eq!(super::cjk_face_index(&microsoft, false), Some(0));
        assert_eq!(super::cjk_face_index(&faces(&[&["微軟正黑體", "Microsoft JhengHei"]]), true), Some(0));
        assert_eq!(super::cjk_face_index(&faces(&[&["WenQuanYi Micro Hei"]]), true), None);
        assert_eq!(super::cjk_face_index(&faces(&[&[]]), false), None);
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
        assert_eq!(super::can_show("bn"), super::bangla_font().is_some() || super::embedded_script("Beng"));
        assert_eq!(super::can_show("th"), super::thai_font().is_some() || super::embedded_script("Thai"));
        assert!(super::can_show("en") && super::can_show("uk"));
    }

    /// Every interface keeps the system UI face first in Proportional when available and
    /// immediately after Hack in Monospace, with special glyphs still covered.
    #[test]
    fn proportional_and_monospace_ordering_and_special_glyphs() {
        use craft::ui::fonts::FontRef;

        let prop = FontRef::proportional();
        let mono = FontRef::monospace();
        for language in crate::i18n::LANGUAGES.iter().map(|entry| entry.code) {
            let stack = super::build_font_stack(language);
            let prop_chain = stack.chain(&prop);
            let mono_chain = stack.chain(&mono);
            #[cfg(not(target_arch = "wasm32"))]
            let has_system_face = super::system_ui_font(language).is_some();
            #[cfg(target_arch = "wasm32")]
            let has_system_face = false;
            let primary_prop = if has_system_face { "system-ui" } else { "Inter-Regular" };
            assert_eq!(prop_chain.first().map(String::as_str), Some(primary_prop), "{language}: {prop_chain:?}");
            assert_eq!(mono_chain.first().map(String::as_str), Some("Hack"), "{language}: {mono_chain:?}");
            assert_eq!(mono_chain.iter().position(|name| name == "system-ui"), has_system_face.then_some(1), "{language}: {mono_chain:?}");
            // craft-ui's semibold roles draw in the same faces, system fallbacks included.
            assert_eq!(stack.chain(&FontRef::named(craft::ui::fonts::SEMIBOLD)), prop_chain, "{language}");
            if language == "vi" && has_system_face {
                assert!(super::can_show("vi"));
                assert!(super::shows_vietnamese("vi"));
            }
            if language == "ar" && super::arabic_font().is_some() {
                assert!(super::can_show("ar"));
                for chain in [prop_chain, mono_chain] {
                    assert!(chain.iter().skip(1).any(|name| name == "system-arabic"), "{language}: {chain:?}");
                }
            }
        }

        // Shortcut symbols, plus the glyphs `icons.rs` paints as Proportional text (− RemoveLeader,
        // ✳ BlockCreate, ❄ LayerFreeze). A missing one panics every kittest harness that draws
        // the toolbar, whatever the interface language.
        let proportional = ['\u{2318}', '\u{21e7}', '\u{21a9}', '\u{2026}', '\u{2212}', '\u{2733}', '\u{2744}'];
        let monospace = ['\u{2318}', '\u{21e7}', '\u{0394}'];
        for language in crate::i18n::LANGUAGES.iter().map(|entry| entry.code) {
            let ctx = egui::Context::default();
            super::install_fonts(&ctx, language);
            let mut output = ctx.run_ui(Default::default(), |_| {});
            output.textures_delta.clear();
            ctx.fonts_mut(|view| {
                for c in proportional {
                    assert!(view.has_glyph(&egui::FontId::proportional(12.0), c), "{language}: {c} (U+{:04X}) missing in Proportional", c as u32);
                }
                for c in monospace {
                    assert!(view.has_glyph(&egui::FontId::monospace(12.0), c), "{language}: {c} (U+{:04X}) missing in Monospace", c as u32);
                }
            });
        }
    }

    /// The Vietnamese interface puts its system face first in Proportional and right after Hack in
    /// Monospace (Monospace text stays monospaced), and both families show the tone-marked letters.
    #[test]
    fn the_vietnamese_system_face_leads_proportional_and_follows_hack_in_monospace() {
        use craft::ui::fonts::FontRef;

        if super::vietnamese_font().is_none() {
            return;
        }
        let stack = super::build_font_stack("vi");
        let prop = stack.chain(&FontRef::proportional());
        let mono = stack.chain(&FontRef::monospace());
        assert_eq!(prop.first().map(String::as_str), Some("system-ui"), "{prop:?}");
        assert_eq!(mono.iter().take(2).map(String::as_str).collect::<Vec<_>>(), ["Hack", "system-ui"], "{mono:?}");

        let ctx = egui::Context::default();
        super::install_fonts(&ctx, "vi");
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
        ctx.fonts_mut(|view| {
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                for c in "Tiếng Việt ệ ơ ư".chars() {
                    assert!(view.has_glyph(&egui::FontId::new(12.0, family.clone()), c), "missing {c} in {family:?}");
                }
            }
        });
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

    /// On-demand web UI fonts resolve Devanagari ("हिन्दी देवनागरी") and other Indic scripts
    /// through `UiFonts::served_faces` without embedding them in the wasm binary.
    #[test]
    fn indic_text_resolves_via_served_faces() {
        let served = |family: &'static str, scripts: &'static [&'static str], start: u32, end: u32| {
            let coverage: &'static [u8] = Box::leak(craft_fonts_build::coverage::encode(&[(start, end)]).into_boxed_slice());
            craft_fonts_build::ServedFace { family, style: "Regular", scripts, index: 0, url: "fonts/ui/test.ttf", size: 1, integrity: "", coverage }
        };
        let faces = [
            served("Noto Sans Devanagari", &["Deva"], 0x0900, 0x097F),
            served("Noto Sans Bengali", &["Beng"], 0x0980, 0x09FF),
            served("Noto Sans Gurmukhi", &["Guru"], 0x0A00, 0x0A7F),
            served("Noto Sans Gujarati", &["Gujr"], 0x0A80, 0x0AFF),
            served("Noto Sans Oriya", &["Orya"], 0x0B00, 0x0B7F),
            served("Noto Sans Telugu", &["Telu"], 0x0C00, 0x0C7F),
            served("Noto Sans Kannada", &["Knda"], 0x0C80, 0x0CFF),
            served("Noto Sans Malayalam", &["Mlym"], 0x0D00, 0x0D7F),
        ];
        let stack = super::web_ui_fonts("en", &faces, None).stack();
        let prop = craft::ui::fonts::FontRef::proportional();
        for c in "हिन्दी देवनागरी".chars().filter(|c| !c.is_whitespace()) {
            let downloads = stack.downloads_for(&prop, c);
            assert!(
                downloads.iter().any(|f| f.family == "Noto Sans Devanagari"),
                "Devanagari U+{:04X} did not resolve to Noto Sans Devanagari: {downloads:?}",
                c as u32
            );
        }
        for (sample, expected) in [
            ('ব', "Noto Sans Bengali"),
            ('ਪ', "Noto Sans Gurmukhi"),
            ('ગ', "Noto Sans Gujarati"),
            ('ଓ', "Noto Sans Oriya"),
            ('త', "Noto Sans Telugu"),
            ('ಕ', "Noto Sans Kannada"),
            ('മ', "Noto Sans Malayalam"),
        ] {
            let downloads = stack.downloads_for(&prop, sample);
            assert!(downloads.iter().any(|f| f.family == expected), "Indic U+{:04X} did not resolve to {expected}: {downloads:?}", sample as u32);
        }
    }
    /// Han characters that a Japanese face and a Chinese face both draw, in code point order.
    const SHARED_HAN: [char; 4] = ['\u{5236}', '\u{5716}', '\u{590D}', '\u{5C64}'];

    /// A synthetic font with one square glyph per character of [`SHARED_HAN`], named `family`.
    fn han_font(family: &str) -> Vec<u8> {
        use super::sfnt_support as sfnt;
        let square = vec![(0, 0), (100, 0), (100, 100), (0, 100)];
        let mut glyphs = vec![sfnt::notdef()];
        let mut cmap = Vec::new();
        for (index, c) in SHARED_HAN.iter().enumerate() {
            glyphs.push(sfnt::glyph(std::slice::from_ref(&square)));
            cmap.push((*c as u16, *c as u16, (index as i32 + 1 - *c as i32) as i16));
        }
        sfnt::bytes(&sfnt::Sfnt {
            glyphs: &glyphs,
            cmap: &cmap,
            advance: 1000,
            lsb: 0,
            metrics: glyphs.len(),
            fs_type: 0,
            ink_box: [0, 0, 100, 100],
            family: Some(family),
        })
    }

    /// The interface font stack for `language` in a build that embedded a Japanese face (as the
    /// release builds do: BIZ UDPGothic) and on a computer with a Chinese face installed. Both are
    /// synthetic and draw the same Han characters, so the stack's order alone decides which one
    /// draws them. `with_installed` leaves the installed face out.
    fn stack_with_embedded_japanese(language: &str, with_installed: bool) -> craft::ui::fonts::Stack {
        let japanese: &'static [u8] = Box::leak(han_font("BIZ UDPGothic").into_boxed_slice());
        let embedded = craft::ui::fonts::EmbeddedFace::new("BIZ UDPGothic", "Regular", &["Jpan", "Latn"], japanese);
        let stack = craft::ui::fonts::UiFonts::new(&craft::ui::fonts::I18nScripts).craft_faces(&[embedded]).ui_language(language).stack();
        let installed = with_installed.then(|| egui::FontData::from_owned(han_font("Installed Chinese")));
        super::finish_font_stack(stack, language, installed, &["BIZ UDPGothic Regular".to_owned()])
    }

    /// The face that draws `c` first in `family` once `stack` is installed on a headless context.
    fn first_face_for(stack: &craft::ui::fonts::Stack, family: &egui::FontFamily, c: char) -> Option<String> {
        let ctx = egui::Context::default();
        stack.install(&ctx);
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
        ctx.fonts_mut(|view| view.characters(family).get(&c).and_then(|names| names.first().cloned()))
    }

    /// With craft-fonts embedded, the Japanese faces also draw Han. A Chinese interface must still
    /// draw its Han characters with the installed Chinese face, as it did before the on-demand
    /// loader (#3886): the loader only supplies characters no face of the stack has, and the
    /// Japanese faces have most of them.
    #[test]
    fn an_installed_chinese_font_precedes_embedded_japanese_faces() {
        // Every language and family is checked, so a failure reports all of them.
        let mut wrong = Vec::new();
        for language in ["zh-TW", "zh"] {
            let stack = stack_with_embedded_japanese(language, true);
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                for c in SHARED_HAN {
                    let first = first_face_for(&stack, &family, c);
                    if first.as_deref() != Some("system-han") {
                        wrong.push(format!("{language} {family:?} U+{:04X}: first face is {first:?}", c as u32));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "the installed Chinese face is not first:\n{}", wrong.join("\n"));

        // It sits on the Latin baseline, as the faces the on-demand loader adds do.
        let definitions = stack_with_embedded_japanese("zh", true).flat_definitions();
        let tweak = &definitions.font_data["system-han"].tweak;
        assert!(matches!(tweak.fallback_align, egui::epaint::text::FallbackAlign::Baseline), "{:?}", tweak.fallback_align);
    }

    /// The other interfaces keep the order they have: an installed Chinese face is not put before the
    /// embedded face for them, so Japanese keeps BIZ UDPGothic first.
    #[test]
    fn languages_other_than_chinese_keep_their_embedded_face_first() {
        for language in crate::i18n::LANGUAGES.iter().map(|entry| entry.code).filter(|code| !code.starts_with("zh")) {
            let without = stack_with_embedded_japanese(language, false);
            let with = stack_with_embedded_japanese(language, true);
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                for c in SHARED_HAN {
                    let expected = first_face_for(&without, &family, c);
                    assert!(expected.is_some(), "{language} {family:?} U+{:04X}: no face draws it", c as u32);
                    assert_eq!(first_face_for(&with, &family, c), expected, "{language} {family:?} U+{:04X}", c as u32);
                }
            }
        }
    }

    /// With no embedded face that draws Han (a build without craft-fonts), the installed face is not
    /// added to the chain: the on-demand loader supplies the Han characters.
    #[test]
    fn no_installed_face_is_added_when_no_embedded_face_draws_han() {
        let stack = craft::ui::fonts::UiFonts::new(&craft::ui::fonts::I18nScripts).ui_language("zh").stack();
        let installed = Some(egui::FontData::from_owned(han_font("Installed Chinese")));
        let stack = super::finish_font_stack(stack, "zh", installed, &[]);
        for family in [craft::ui::fonts::FontRef::proportional(), craft::ui::fonts::FontRef::monospace()] {
            assert!(!stack.chain(&family).iter().any(|name| name == "system-han"));
        }
    }
}
