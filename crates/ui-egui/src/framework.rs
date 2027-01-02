//! The craft-ui runtime, hosted from CADCraft's own eframe `App` (craft-libs docs/craft-framework.md, section 2.2).
//! The desktop app calls [`install`] once, [`CadApp::before_input`] in `raw_input_hook` after CADCraft's own hook,
//! [`CadApp::close_path`] last in `logic`, and [`before_ui`] first in `ui`; the browser build and tests install with
//! [`install_headless`]. The framework dialogs run on [`CadApp::framework_dialogs`] after CADCraft's own UI.
//!
//! The runtime takes Escape, Tab and the clipboard events for the whole window unless one of CADCraft's own egui
//! widgets has the keyboard. The window's Escape is read with [`escape_pressed`]; the drawing is declared to the
//! runtime with [`host_canvas`], which keeps Enter, the arrows, the edit chords and the clipboard events in egui's
//! input for the command line and CADCraft's shortcuts while nothing has the focus.

use std::sync::{Arc, OnceLock};

use craft::host::target::ShellInfo;
use craft::host::{AppInfo, Host};
use craft::keymap::Overrides;
use craft::ui::fonts::{I18nScripts, SystemFonts, UiFonts};
use craft::ui::runtime::commands::{CommandInput, CommandSet as _, EditCommands, FirePhase, FireSource, Fired, NavCommand};
use craft::ui::runtime::env::{RootEnv, Scale};
use craft::ui::runtime::focus::{EditSet, KeepKeys, KeyUse};
use craft::ui::runtime::frame::{FrameInput, FrameOutput};
use craft::ui::runtime::keys::{Intent, with_window_intents};
use craft::ui::runtime::overlay::{self, OpenFilter};
use craft::ui::shell::embed::{self, CloseDecision};
use craft::window::system::WindowSystem;
use egui::ViewportId;

use crate::CadApp;
use crate::options::INTERFACE_SCALES;

/// Each pass of the root window, first in `App::ui`: hands the runtime the native window it answers the hit test of
/// (Windows) and fits the window to its monitor once.
#[cfg(not(target_arch = "wasm32"))]
pub use craft::ui::shell::embed::before_ui;

/// The override variable's prefix: `CADCRAFT_TITLEBAR`.
#[cfg(not(target_arch = "wasm32"))]
const PREFIX: craft::window::Prefix = craft::window::Prefix::new("CADCRAFT");

/// The scripts of the interface languages, for the font stack.
static SCRIPTS: I18nScripts = I18nScripts;

/// The runtime's first font stack: egui's bundled faces and no installed system fonts. CADCraft's own definitions
/// ([`crate::theme::install_fonts`]) replace it in the first pass, before anything is drawn.
fn ui_fonts() -> UiFonts<'static> {
    UiFonts::new(&SCRIPTS).system_fonts(SystemFonts::Off)
}

fn install_with(ctx: &egui::Context, shell: ShellInfo, windows: Arc<dyn WindowSystem>, frame: Option<Decision>) -> Result<(), String> {
    let mut spec = craft::ui::InstallSpec::new(shell, windows).app_id(crate::os_window::app_id());
    if let Some(frame) = frame {
        spec = spec.frame(frame);
    }
    embed::install(ctx, spec, &ui_fonts()).map(drop).map_err(|error| format!("the UI runtime could not be installed: {error}"))
}

/// Who draws the main window's frame, decided once before the window opens: on macOS the traffic lights sit over
/// CADCraft's title row (a full-size content view with a hidden title), elsewhere the system draws the frame.
/// `CADCRAFT_TITLEBAR=system` keeps the macOS title bar. `None` where the system decides alone.
#[cfg(not(target_arch = "wasm32"))]
pub fn frame_decision(forced_x11: bool) -> Option<Decision> {
    use craft::host::target::Backend;
    let backend = if forced_x11 { Backend::X11 } else { Backend::from_env() };
    cfg!(target_os = "macos").then(|| craft::window::policy::decide_for(PREFIX, backend, craft::window::policy::TitleBarPref::Integrated))
}

/// Installs the runtime on the desktop window's context, once, before the first pass. `forced_x11` when the app
/// opens its window through XWayland; `frame` is [`frame_decision`]'s.
#[cfg(not(target_arch = "wasm32"))]
pub fn install(ctx: &egui::Context, forced_x11: bool, frame: Option<Decision>) -> Result<(), String> {
    use craft::host::target::Backend;
    let backend = if forced_x11 { Backend::X11 } else { Backend::from_env() };
    install_with(ctx, ShellInfo::default().backend(backend), Arc::new(craft::window::system::SystemWindows), frame)
}

/// Use CADCraft's existing interface palette in both the shared widgets and the
/// surrounding drawing tools. Keep one definition per surface for the token cache.
fn cad_theme(dialog: bool) -> Option<Arc<craft::theme::ThemeDef>> {
    use crate::theme::Tokens;
    use craft::theme::{ColorToken as C, ModePins, Pins, Rgba, ThemeDef, ThemeId};

    fn colors(mode: egui::Theme, dialog: bool) -> Pins {
        let t = Tokens::of(mode);
        [
            (C::SurfaceBackground, t.chrome_dark),
            (C::SurfaceChrome, t.chrome),
            (C::SurfacePanel, if dialog { t.chrome } else { t.panel }),
            (C::SurfaceRaised, t.chrome),
            (C::SurfaceSunken, t.field),
            (C::SurfaceControl, t.control),
            (C::TextNormal, t.text),
            (C::TextMuted, t.text_dim),
            (C::TextFaint, t.text_faint),
            (C::TextDisabled, t.text_faint),
            (C::TextOnSelected, t.text),
            (C::LineBorder, t.border),
            (C::LineDivider, t.border),
            (C::LineControlEdge, t.field),
            (C::LineFocus, t.accent),
            (C::AccentSolid, t.accent),
            (C::AccentSoft, t.tab_active),
            (C::AccentBorder, t.accent),
            (C::StateHover, t.control_hover),
            (C::StatePressed, t.accent),
            (C::StateSelected, t.select_bg),
            (C::StateDisabledFill, t.panel),
        ]
        .into_iter()
        .map(|(token, color)| (token, Rgba(color.to_srgba_unmultiplied())))
        .collect()
    }

    static ROOT: OnceLock<Option<Arc<ThemeDef>>> = OnceLock::new();
    static DIALOG: OnceLock<Option<Arc<ThemeDef>>> = OnceLock::new();
    let cache = if dialog { &DIALOG } else { &ROOT };
    cache
        .get_or_init(|| {
            let mut theme = craft::theme::builtins().iter().find(|t| t.id == ThemeId::suite_default())?.clone();
            theme.id = ThemeId::parse(if dialog { "cadcraft.dialog" } else { "cadcraft.interface" }).ok()?;
            theme.name = "CADCraft".into();
            theme
                .shape
                .get_or_insert(craft::theme::ShapeSeed {
                    radius: None,
                    radius_offset: None,
                    button_radius: None,
                    edge: None,
                    knob: None,
                    wells: None,
                })
                .button_radius = Some(3.0);
            theme.pins = ModePins { dark: colors(egui::Theme::Dark, dialog), light: colors(egui::Theme::Light, dialog) };
            Some(Arc::new(theme))
        })
        .clone()
}

/// Craft uses the panel token for both docked palettes and floating dialogs.
/// CADCraft uses its window fill for the latter, including in light mode.
pub(crate) fn dialog_theme() -> craft::ui::contract::ThemeScope {
    let scope = craft::ui::contract::ThemeScope::new();
    match cad_theme(true) {
        Some(theme) => scope.theme(theme),
        None => scope,
    }
}

/// Settings forms with compact choices use CADCraft's control fill for the mark wells
/// and the selection pair for page buttons. Keep ordinary text fields on the field fill.
pub(crate) fn dialog_controls() -> craft::ui::contract::ThemeScope {
    use craft::theme::{ColorToken as C, ThemeDef, ThemeId};
    static CONTROLS: OnceLock<Option<Arc<ThemeDef>>> = OnceLock::new();
    let def = CONTROLS.get_or_init(|| {
        let mut theme = (*cad_theme(true)?).clone();
        theme.id = ThemeId::parse("cadcraft.choices").ok()?;
        for pins in [&mut theme.pins.light, &mut theme.pins.dark] {
            pins.refs.insert(C::SurfaceSunken, C::SurfaceControl);
            pins.refs.insert(C::LineControlEdge, C::SurfaceControl);
        }
        theme.pins.light.refs.insert(C::StatePressed, C::StateSelected);
        Some(Arc::new(theme))
    });
    match def {
        Some(theme) => craft::ui::contract::ThemeScope::new().theme(theme.clone()),
        None => dialog_theme(),
    }
}

/// Match the font roles and control heights in `theme::apply`. Keep the
/// allocation stable so Craft can cache the resolved sizes across frames.
fn cad_sizes() -> Arc<craft::theme::AppSizes> {
    static SIZES: OnceLock<Arc<craft::theme::AppSizes>> = OnceLock::new();
    SIZES.get_or_init(|| Arc::new(craft::theme::AppSizes::parse_or_default(include_bytes!("sizes.json")))).clone()
}

/// State for a click-triggered Craft context menu opened through [`context_menu`].
#[derive(Clone, Copy, Default)]
struct ContextMenuState {
    shown: bool,
    epoch: u64,
    at_pointer: bool,
    last_frame: u64,
}

/// Shows a Craft context menu for `opener` only on a genuine secondary click (`secondary_clicked()`)
/// or a keyboard/accessibility context-menu request (Shift+F10, Menu key, AccessKit
/// `ShowContextMenu`), never on a right-button drag that ends over `opener`. Returns whether the
/// menu remains open after this pass.
pub(crate) fn context_menu(
    ui: &mut egui::Ui,
    label: impl Into<craft::ui::runtime::env::Label>,
    opener: &egui::Response,
    id_salt: impl egui::AsIdSalt,
    mut body: impl FnMut(&mut egui::Ui),
) -> bool {
    use craft::ui::contract::overlay::Anchor;
    use craft::ui::contract::{Bind, Props as _, ShowContainer as _, Trigger};
    use craft::ui::menu::Menu;

    let ctx = ui.ctx().clone();
    if opener.enabled() {
        craft::ui::contract::overlay::offer_context_menu(&ctx, opener.id);
        ctx.accesskit_node_builder(opener.id, |node| node.add_action(egui::accesskit::Action::ShowContextMenu));
    }
    let state_id = egui::Id::unique(("cc_context_menu_state", opener.id)).with(id_salt);
    let frame = ctx.cumulative_frame_nr();
    let real = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(&ctx);
    let mut state = ui.data(|d| d.get_temp::<ContextMenuState>(state_id)).unwrap_or_default();
    if state.shown && state.last_frame.saturating_add(1) < frame {
        state.shown = false;
    }
    if real {
        let by_pointer = opener.enabled() && (opener.secondary_clicked() || ctx.read_response(opener.id).is_some_and(|raw| raw.secondary_clicked()));
        let by_intent = if opener.enabled() {
            let mut intents = craft::ui::runtime::keys::intents_of(&ctx, Some(opener.id), false);
            let taken = intents.take(craft::ui::runtime::keys::Intent::ContextMenu);
            if taken {
                craft::ui::runtime::keys::settle(&ctx, Some(opener.id), &intents);
            }
            taken
        } else {
            false
        };
        let by_egui_key = opener.enabled() && opener.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
        let by_accesskit = opener.enabled() && ui.input(|i| i.has_accesskit_action_request(opener.id, egui::accesskit::Action::ShowContextMenu));
        let by_key = by_intent || by_egui_key || by_accesskit;
        if by_pointer || by_key {
            state.shown = true;
            state.epoch = state.epoch.wrapping_add(1);
            state.at_pointer = by_pointer;
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_context_menu_opened_frame"), frame));
            note_popup_opened_in_frame(&ctx, frame);
        }
        state.last_frame = frame;
    }
    if !state.shown {
        if real {
            ui.data_mut(|d| d.insert_temp(state_id, state));
        }
        return false;
    }
    let mut shown = state.shown;
    let menu_id = egui::Id::unique((state_id, state.epoch));
    // When the opener kept focus while the menu is up (the drawing on a pointer-opened
    // shortcut menu), Escape cancels the drawing's command and also closes this menu, leaving
    // any open submenu above it to handle its own Escape.
    if real
        && opener.has_focus()
        && overlay::top(&ctx) == Some(menu_id)
        && (escape_pressed(&ctx) || !craft::ui::runtime::keys::escape_places(&ctx).is_empty())
    {
        overlay::request_close(&ctx, menu_id, overlay::CloseReason::Escape);
    }
    let out = Menu::new(label)
        .id(menu_id)
        .opened_by(opener, Trigger::Manual)
        .anchor(if state.at_pointer { Anchor::Pointer } else { Anchor::Response })
        .open(Bind::bound(&mut shown))
        .show(ui, |ui, _| body(ui));
    if out.output.closed.is_some() {
        shown = false;
    }
    if real {
        state.shown = shown;
        if !shown
            && state.at_pointer
            && !matches!(out.output.closed, Some(overlay::CloseReason::FocusLeft(_)))
            && !overlay::any_open(&ctx, OpenFilter::Modal)
            && !popup_opened_in_frame(&ctx, frame)
        {
            let own_family = overlay::family(&ctx, menu_id);
            let other_popup_open = overlay::open_popups(&ctx).iter().any(|(id, _, _)| *id != menu_id && !own_family.contains(id));
            if !other_popup_open {
                return_focus_to_drawing(&ctx);
            }
        }
        ui.data_mut(|d| d.insert_temp(state_id, state));
    }
    shown
}

/// The button of a dropdown uses the same fill as other command buttons.
/// Reserve the sunken fill for values that accept text.
pub(crate) fn select<'a, T: craft::behavior::Value + 'static>(
    label: impl Into<craft::ui::runtime::env::Label>,
    value: craft::ui::contract::Bind<'a, T>,
    entries: &'a [craft::ui::contract::Entry<T>],
) -> craft::ui::pickers::Select<'a, T> {
    craft::ui::pickers::Select::new(label, value, entries).look(craft::ui::pickers::SelectLook::Filled).no_wheel_when_focused()
}

fn cad_root() -> RootEnv {
    let mut root = RootEnv::new().density(craft::theme::Size::Compact).pointer_scoped_field_wheel(true);
    root.sizes = cad_sizes();
    // The ruled header leaves room below the close action. Match that gap to
    // the space inside the top border so the button sits midway to the divider.
    root.values.set(craft::ui::dialog::DialogHeaderLook::Ruled);
    root.values.set(craft::ui::dialog::DialogTitleAlign::Centre);
    root.values.set(craft::ui::tabs::DialogTabLook::Filled);
    root.values.set(craft::ui::choice::ChoiceLook::Well);
    root.values.set(craft::ui::menu::MenuTitleLook::Button);
    root.values.set(craft::ui::sections::DialogButtonLook::Filled);
    root.values.set(craft::ui::buttons::PushButtonLook::Filled);
    root.values.set(craft::ui::buttons::TextToggleLook::new(craft::ui::buttons::ActiveLook::Solid).flat());
    match cad_theme(false) {
        Some(theme) => root.library_theme(theme),
        None => root,
    }
}

/// Installs the runtime on a context with no native window of its own: the browser build's canvas and test windows.
pub fn install_headless(ctx: &egui::Context) {
    if let Err(error) = install_with(ctx, ShellInfo::default(), Arc::new(craft::window::system::NoWindows), None) {
        log::warn!("{error}");
        return;
    }
    // Standalone views have no eframe raw-input hook. Seed the same initial
    // appearance and function-key bindings as the drawing window. The web
    // shell supplies the user's preferences on its first frame.
    embed::before_input(ctx, |_| {
        FrameInput::new(cad_root().mode(craft::theme::Mode::Dark)).commands(CommandInput::new().overrides(command_overrides())).host(host())
    });
}

/// Who CADCraft is to the framework's dock and dialogs (the update dialogs show its name and icon).
pub(crate) fn host() -> Arc<Host> {
    Arc::new(
        Host::builder(AppInfo { id: "cadcraft", name: "CADCraft", version: env!("CARGO_PKG_VERSION") })
            .icon_png(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.cadcraft.png"))
            .build(),
    )
}

/// Every function key is CADCraft's to assign (Tools ▸ Shortcuts records any of them), so the runtime's F6 and
/// Shift+F6 pane moves are unbound. Overrides are keyed by command id, which the command set gives.
fn command_overrides() -> Arc<Overrides> {
    static OVERRIDES: OnceLock<Arc<Overrides>> = OnceLock::new();
    OVERRIDES
        .get_or_init(|| {
            let mut overrides = Overrides::new();
            for id in [NavCommand::NextPane.id(), NavCommand::PreviousPane.id()] {
                overrides.insert(id, Vec::new());
            }
            Arc::new(overrides)
        })
        .clone()
}

impl CadApp {
    /// The framework's part of `App::raw_input_hook`, once per frame before the first pass: takes what the runtime
    /// gathered since the last frame and gives the coming passes the root values (theme mode, interface scale).
    pub fn before_input(&mut self, ctx: &egui::Context) {
        embed::before_input(ctx, |output| self.frame_input(ctx, output));
    }

    /// Takes the Copy, Cut and Paste chords the runtime ran as its own `edit.*` commands, because nothing in a
    /// floating panel's window had them (the runtime keeps those clipboard events out of the window's input, so
    /// [`CadApp::forward_native_input`] never sees them). The shortcuts read them as the clipboard events they stand
    /// for, with the paste's text. Undo, Redo, Select All and Delete are not read here: their keys are still forwarded.
    /// A chord with Shift (COPYBASE, PASTEBLOCK) is no `edit.*` command and arrives as a key press.
    pub fn queue_fired_edits(&mut self, ctx: &egui::Context, fired: &[Fired]) {
        let before = self.fired_edits.len();
        for fired in fired.iter().filter(|fired| fired.source == FireSource::Key && fired.phase == FirePhase::Press && !fired.mods.shift) {
            match fired.command.id.as_str() {
                id if id == EditCommands::Copy.id() => self.fired_edits.push(egui::Event::Copy),
                id if id == EditCommands::Cut.id() => self.fired_edits.push(egui::Event::Cut),
                // What the paste delivered: its text, or its picture when the clipboard holds one and no text (the
                // main window gets `PasteImage` then). A paste with neither sends no event, as in the main window.
                id if id == EditCommands::Paste.id() => {
                    let content = fired.pasted.as_ref();
                    if let Some(text) = content.and_then(|content| content.text.as_deref()) {
                        self.fired_edits.push(egui::Event::Paste(text.to_string()));
                    } else if let Some(image) = content.and_then(|content| content.image.as_ref()) {
                        self.fired_edits.push(egui::Event::PasteImage(image.clone()));
                    }
                }
                _ => {}
            }
        }
        if self.fired_edits.len() > before {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// The root values of this frame. CADCraft registers no commands with the runtime and lets it toggle no chrome, so
    /// it acts only on the clipboard commands the output carries. The interface scale is the Options value: the runtime
    /// is the one writer of egui's zoom factor. While one of CADCraft's own modals shows (Save Changes, the lossy-save
    /// warning, Drawing Recovery, an egui modal), the runtime blocks the panels floated into windows of their own.
    fn frame_input(&mut self, ctx: &egui::Context, output: FrameOutput) -> FrameInput {
        self.queue_fired_edits(ctx, &output.fired);
        let mode = match self.ui.theme.resolve(ctx.system_theme()) {
            egui::Theme::Light => craft::theme::Mode::Light,
            egui::Theme::Dark => craft::theme::Mode::Dark,
        };
        let motion = if self.shows_animations() { craft::behavior::MotionMode::Full } else { craft::behavior::MotionMode::Off };
        let root = cad_root().mode(mode).motion(motion).scale(Scale::new(self.options.interface_scale));
        let app_modal = crate::docking::native_input_blocked(self, ctx).then_some(ViewportId::ROOT);
        FrameInput::new(root).commands(CommandInput::new().overrides(command_overrides())).host(Arc::clone(&self.framework_host)).app_modal(app_modal)
    }

    /// The keyboard zoom: Ctrl+=, Ctrl++ and Ctrl+- (Cmd on macOS) step the Options dialog's interface scale by a tenth
    /// within its limits, and Ctrl+0 sets it back to the system's own size, also while a text field has the keyboard.
    /// It takes the keys out of `viewport`'s input, so it runs after the shortcuts, where the user may have given one of
    /// these keys to a command. A shortcut being recorded gets them, and in the browser they zoom the page.
    pub(crate) fn zoom_keys(&mut self, ctx: &egui::Context, viewport: ViewportId) {
        use egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_IN_SECONDARY, ZOOM_OUT, ZOOM_RESET};
        if cfg!(target_arch = "wasm32") || crate::keys::recording(ctx) {
            return;
        }
        let (smallest, largest) = (*INTERFACE_SCALES.start(), *INTERFACE_SCALES.end());
        let step = |scale: f32, by: f32| ((scale + by).clamp(smallest, largest) * 10.0).round() / 10.0;
        let shown = self.options.interface_scale;
        let scale = ctx.input_mut_for(viewport, |input| {
            if input.consume_shortcut(&ZOOM_RESET) {
                return 1.0;
            }
            let mut scale = shown;
            if input.consume_shortcut(&ZOOM_IN) || input.consume_shortcut(&ZOOM_IN_SECONDARY) {
                scale = step(scale, 0.1);
            }
            if input.consume_shortcut(&ZOOM_OUT) {
                scale = step(scale, -0.1);
            }
            scale
        });
        if scale != shown {
            self.options.interface_scale = scale;
            // The next frame's root values carry it.
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// The framework's part of `App::logic`, after CADCraft's own: the root window's close path. Unsaved drawings hold
    /// the window open while Save Changes asks about each ([`CadApp::request_quit`]); otherwise it closes.
    pub fn close_path(&mut self, ctx: &egui::Context) {
        embed::logic(ctx, || if self.request_quit() { CloseDecision::Hold } else { CloseDecision::Close });
    }

    /// The framework dialogs open on [`CadApp::framework_dialogs`], once per pass after CADCraft's own UI.
    pub(crate) fn run_framework_dialogs(&mut self, ui: &mut egui::Ui) {
        self.framework_dialogs.run(ui);
    }
}

/// The drawing's widget, the window's document canvas.
pub(crate) fn drawing_id() -> egui::Id {
    egui::Id::unique("cadcraft-drawing")
}

/// Declares the drawing, drawn in this pass, as the window's document canvas. With nothing focused it is the window's
/// key target: Enter, the arrows, Delete, the edit chords and the clipboard events stay in egui's input for the command
/// line and CADCraft's shortcuts. Tab and Shift+Tab stop at the drawing; with `keeps_tab` the focused drawing keeps
/// them in egui's input, else they move on from it.
pub(crate) fn host_canvas(ctx: &egui::Context, keeps_tab: bool) {
    const KEYS: KeyUse = KeyUse::CANVAS.with_edits(EditSet::ALL);
    let keys = if keeps_tab { KEYS.with_keep(KeepKeys::Tab) } else { KEYS };
    craft::ui::runtime::focus::host_canvas(ctx, drawing_id(), keys);
}

/// Whether a modal dialog, CADCraft's, egui's or the framework's, or a menu or picker is up. A framework menu holds
/// the focus in its own layer.
pub(crate) fn overlay_open(app: &CadApp, ctx: &egui::Context) -> bool {
    crate::docking::native_input_blocked(app, ctx)
        || egui::Popup::is_any_open(ctx)
        || overlay::any_open(ctx, OpenFilter::Modal)
        || !overlay::open_popups(ctx).is_empty()
}

/// The framework's open menus, lists and dropdowns. A palette opened from a column collapsed to icons is a
/// popup too, but stays open while the user draws: it floats, so its own rect stands for its anchor.
fn menus(ctx: &egui::Context) -> impl Iterator<Item = egui::Id> {
    overlay::open_popups(ctx).into_iter().filter(|(_, anchor, rect)| anchor != rect).map(|(id, ..)| id)
}

/// Whether a menu, list or dropdown is open, egui's or the framework's.
pub(crate) fn menu_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx) || menus(ctx).next().is_some()
}

/// Close what [`menu_open`] finds, as a press outside it does.
pub(crate) fn close_menus(ctx: &egui::Context) {
    egui::Popup::close_all(ctx);
    menus(ctx).for_each(|id| overlay::request_close(ctx, id, overlay::CloseReason::Outside));
}

/// Whether a [`context_menu`] already opened earlier in `frame`, so an outer region fallback menu
/// gives child context menus priority.
pub(crate) fn context_menu_opened_in_frame(ctx: &egui::Context, frame: u64) -> bool {
    ctx.data(|d| d.get_temp::<u64>(egui::Id::unique("cc_context_menu_opened_frame"))) == Some(frame)
}

/// Records that a menu or popover opened during `frame`, so another menu closing in the same
/// pass does not pull focus away from the newly opened one.
pub(crate) fn note_popup_opened_in_frame(ctx: &egui::Context, frame: u64) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_popup_opened_frame"), frame));
}

/// Whether another menu or popover opened during `frame`.
pub(crate) fn popup_opened_in_frame(ctx: &egui::Context, frame: u64) -> bool {
    ctx.data(|d| d.get_temp::<u64>(egui::Id::unique("cc_popup_opened_frame"))) == Some(frame)
}

/// Whether the Craft text field `id` currently holds editing focus, including while its shared
/// right-click edit menu is open (which moves keyboard focus into the menu layer without ending
/// the edit).
pub(crate) fn text_field_active(ctx: &egui::Context, id: egui::Id) -> bool {
    let menu = craft::ui::runtime::memory::sub(id, ("popup", craft::ui::contract::EDIT_MENU));
    let menu_active = overlay::is_open(ctx, menu) || overlay::opening(ctx, menu);
    if menu_active {
        let frame = ctx.cumulative_frame_nr();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_context_menu_opened_frame"), frame));
    }
    craft::ui::runtime::focus::is_focused(ctx, id) || menu_active
}

/// Whether a modal, popup or shortcut recorder gets Escape ahead of a drawing editor.
pub(crate) fn editor_escape_blocked(app: &CadApp, ctx: &egui::Context) -> bool {
    overlay_open(app, ctx) || app.framework_dialogs.shows_modal() || crate::keys::recording(ctx)
}

/// Whether a widget other than the drawing has the keyboard. The command line and CADCraft's shortcuts have it
/// otherwise: with nothing focused, while the drawing is the focused Tab stop, and while read-only selectable text
/// holds a press-only focus (Craft's input hook still routes Copy, Cut and Select All to that text).
pub(crate) fn widget_has_keyboard(ctx: &egui::Context) -> bool {
    ctx.egui_wants_keyboard_input()
        && !ctx.memory(|memory| memory.has_focus(drawing_id()))
        && !craft::ui::runtime::focus::focused_rec(ctx).is_some_and(|rec| rec.stop.press_only)
}

/// Returns keyboard focus to the drawing (or releases it when no drawing widget is mounted), so
/// subsequent typing reaches the command line instead of staying in a finished control.
pub(crate) fn return_focus_to_drawing(ctx: &egui::Context) {
    let drawing = drawing_id();
    if ctx.read_response(drawing).is_some() {
        craft::ui::runtime::focus::request(ctx, craft::ui::runtime::focus::FocusTarget::Id(drawing));
    } else if let Some(focused) = ctx.memory(|memory| memory.focused()) {
        ctx.memory_mut(|memory| memory.surrender_focus(focused));
    }
}

/// Returns focus to the drawing when `id` still holds keyboard focus (a submit or pick inside `id`,
/// rather than a Tab or click that already moved focus elsewhere).
pub(crate) fn release_focus_if_focused(ctx: &egui::Context, id: egui::Id) {
    if craft::ui::runtime::focus::is_focused(ctx, id) {
        return_focus_to_drawing(ctx);
    }
}

/// Per-opener state for [`return_drawing_focus_after_pointer_popover`].
#[derive(Clone, Copy, Default)]
struct PointerPopoverState {
    was_open: bool,
    by_pointer: bool,
    last_frame: u64,
}

/// Tracks a `Bind::kept()` popover anchored to `opener` and returns keyboard focus to the drawing
/// when a pointer-opened popover closes (pick, Escape, or outside click on non-modal chrome),
/// while leaving keyboard-opened popovers with their normal focus restoration onto `opener`.
pub(crate) fn return_drawing_focus_after_pointer_popover(ui: &egui::Ui, opener: &egui::Response, closed: Option<overlay::CloseReason>) {
    let ctx = ui.ctx();
    if ui.is_sizing_pass() || craft::ui::runtime::measure::active(ctx) {
        return;
    }
    let state_id = egui::Id::unique(("cc_pointer_popover", opener.id));
    let frame = ctx.cumulative_frame_nr();
    let mut state = ui.data(|d| d.get_temp::<PointerPopoverState>(state_id)).unwrap_or_default();
    if state.was_open && state.last_frame.saturating_add(1) < frame {
        state.was_open = false;
    }
    let open = craft::ui::contract::overlay::opened_from(ctx, opener.id);
    if !state.was_open && open {
        state.by_pointer = !opener.flags.contains(egui::response::Flags::FAKE_PRIMARY_CLICKED)
            && (ui.input(|i| i.pointer.primary_pressed()) || opener.is_pointer_button_down_on() || opener.interact_pointer_pos().is_some());
        note_popup_opened_in_frame(ctx, frame);
    }
    if (state.was_open && !open) || closed.is_some() {
        if state.by_pointer
            && !matches!(closed, Some(overlay::CloseReason::FocusLeft(_)))
            && !overlay::any_open(ctx, OpenFilter::Modal)
            && !popup_opened_in_frame(ctx, frame)
        {
            return_focus_to_drawing(ctx);
        }
        state.by_pointer = false;
    }
    state.was_open = open;
    state.last_frame = frame;
    ui.data_mut(|d| d.insert_temp(state_id, state));
}

/// Per-control state for [`show_palette_select`].
#[derive(Clone, Copy, Default)]
struct PaletteSelectState {
    epoch: u64,
    was_open: bool,
    last_frame: u64,
}

/// Shows a palette or status-bar [`Select`](craft::ui::pickers::Select), returning keyboard focus
/// to the drawing when its open popup closes (on a committed pick, Escape, outside click, or
/// toggling the face), without stealing focus if Tab or a click already moved it elsewhere, and
/// keeping focus on a closed list so repeated arrow keys keep stepping it. Bumps the caller's epoch
/// salt when an open popup closes so Craft's click-armed wheel state on the old id is disarmed and
/// turning the wheel over the closed list scrolls the palette instead of stepping the unfocused
/// property.
pub(crate) fn show_palette_select<T: craft::behavior::Value + 'static>(
    ui: &mut egui::Ui,
    slot: impl std::hash::Hash + std::fmt::Debug,
    show: impl FnOnce(&mut egui::Ui, u64) -> craft::ui::contract::EditResponse<T>,
) -> craft::ui::contract::EditResponse<T> {
    // Key the state independently of `ui.id()` so Craft's container measure passes (which use a
    // scratch `Ui` id) and real passes read the same epoch salt.
    let state_id = egui::Id::unique(("cc_palette_select", slot));
    let mut state = ui.data(|d| d.get_temp::<PaletteSelectState>(state_id)).unwrap_or_default();
    let out = show(ui, state.epoch);
    if !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx()) {
        let ctx = ui.ctx();
        let frame = ctx.cumulative_frame_nr();
        let was_open = state.was_open && state.last_frame.saturating_add(1) >= frame;
        let popup_id = craft::ui::runtime::memory::sub(out.response.id, ("popup", "list"));
        let open_in_prev = overlay::open_popups(ctx).iter().any(|(open, _, _)| *open == popup_id);
        let shown_open_this_pass = if ctx.viewport_id() == ViewportId::ROOT {
            let area_id = craft::ui::runtime::memory::sub(popup_id, "area");
            let list_id = out.response.id.with("options");
            ctx.viewport(|v| v.this_pass.widgets.get(list_id).is_some()) && egui::AreaState::load(ctx, area_id).is_some_and(|s| s.interactable)
        } else {
            open_in_prev
        };
        let list_was_open = was_open || open_in_prev;
        let committed = out.events.committed().is_some();
        let closed_by_escape = out.escaped
            || (open_in_prev
                && overlay::top(ctx) == Some(popup_id)
                && !craft::ui::runtime::keys::escape_places(ctx).is_empty()
                && craft::ui::runtime::pointer::press_state(ctx).buttons.is_empty());
        let closed_without_pick = closed_by_escape || (was_open && !shown_open_this_pass);
        if list_was_open && (committed || closed_without_pick) {
            release_focus_if_focused(ctx, out.response.id);
            state.epoch = state.epoch.wrapping_add(1);
            state.was_open = false;
            state.last_frame = frame;
            ctx.request_repaint();
        } else if !list_was_open && !shown_open_this_pass && (out.escaped || field_escaped(ctx, out.response.id)) {
            release_focus_if_focused(ctx, out.response.id);
            state.was_open = false;
            state.last_frame = frame;
            ctx.request_repaint();
        } else {
            state.was_open = shown_open_this_pass;
            state.last_frame = frame;
        }
        ui.data_mut(|d| d.insert_temp(state_id, state));
    }
    out
}

/// Whether Escape was pressed in this pass while the Craft field `id` held focus (including when no
/// draft was typed, so the field's own `escaped` flag stayed false) and no popup or recorder took it.
pub(crate) fn field_escaped(ctx: &egui::Context, id: egui::Id) -> bool {
    !crate::keys::recording(ctx)
        && !craft::ui::runtime::keys::escape_places(ctx).is_empty()
        && craft::ui::runtime::focus::is_focused(ctx, id)
        && craft::ui::runtime::overlay::open_popups(ctx).is_empty()
        && !egui::Popup::is_any_open(ctx)
}

/// Whether Escape was pressed in this pass: from egui while one of CADCraft's own widgets or popups has the keyboard,
/// otherwise the window's cancel, which the runtime routes to no component. Leaves it for later readers.
pub(crate) fn escape_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape)) || window_cancel_pending(ctx)
}

/// Take this pass's Escape, egui's key and the window's cancel, so that no later reader acts on it.
pub(crate) fn take_escape(ctx: &egui::Context) -> bool {
    let key = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let cancel = take_window_cancel(ctx);
    key || cancel
}

/// The index of the first fresh Escape in egui's input, if the window did not route it as Cancel.
pub(crate) fn fresh_escape(events: &[egui::Event]) -> Option<usize> {
    events.iter().position(|event| {
        matches!(event,
        egui::Event::Key { key: egui::Key::Escape, modifiers, pressed: true, repeat: false, .. }
        if modifiers.matches_logically(egui::Modifiers::NONE))
    })
}

fn taken_escape_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("cadcraft-taken-escape", ctx.viewport_id()))
}

/// Record the drawing's cancellation for editors whose fields lost focus on the same press.
pub(crate) fn note_taken_escape(ctx: &egui::Context) {
    let (id, pass) = (taken_escape_id(ctx), ctx.cumulative_pass_nr());
    ctx.data_mut(|data| data.insert_temp(id, pass));
}

/// A field losing focus drops its draft on Escape even when the drawing already acted on it.
pub(crate) fn edit_escape_pressed(ctx: &egui::Context) -> bool {
    let (id, pass) = (taken_escape_id(ctx), ctx.cumulative_pass_nr());
    escape_pressed(ctx) || ctx.data(|data| data.get_temp::<u64>(id) == Some(pass))
}

/// Take one physical press, leaving any later Escape in the pass available to its next owner.
pub(crate) fn take_fresh_escape(ctx: &egui::Context) -> bool {
    let taken = ctx.input_mut(|input| fresh_escape(&input.events).map(|at| input.events.remove(at)).is_some()) || take_window_cancel(ctx);
    if taken {
        note_taken_escape(ctx);
    }
    taken
}

pub(crate) fn take_window_cancel(ctx: &egui::Context) -> bool {
    with_window_intents(ctx, false, |intents| intents.take(Intent::Cancel))
}

/// Whether the window's cancel (an Escape while nothing has framework focus) is there and untaken.
pub(crate) fn window_cancel_pending(ctx: &egui::Context) -> bool {
    let mut pending = false;
    with_window_intents(ctx, false, |intents| {
        pending = intents.untaken(&Intent::Cancel);
        false
    });
    pending
}

/// The window frame the app decides, for the main window's builder and the runtime.
pub use craft::window::policy::Decision;

/// `builder` with the decided `frame` applied: the macOS inset frame's full-size content view and hidden title.
pub fn apply_frame(builder: egui::ViewportBuilder, frame: Option<&Decision>) -> egui::ViewportBuilder {
    match frame {
        Some(decision) => craft::window::policy::apply(builder, &decision.frame),
        None => builder,
    }
}

/// Whether CADCraft draws the title row: the frame is not the system's.
pub fn draws_title_row(frame: Option<&Decision>) -> bool {
    frame.is_some_and(|decision| !matches!(decision.frame, craft::window::policy::Frame::Native))
}

#[test]
fn compact_sizes_are_accepted_by_the_framework() {
    // One invalid value discards the whole file, including glyphs and typography.
    let sizes = craft::theme::AppSizes::parse(include_bytes!("sizes.json")).unwrap();
    assert!(!sizes.is_empty());
}

/// A drawing preview is rendered by the CAD engine and cached by its manager.
/// Let Craft place and describe the texture without uploading a second copy.
pub(crate) fn preview(ui: &mut egui::Ui, texture: &egui::TextureHandle, size: egui::Vec2) {
    use craft::ui::{contract::Show as _, display::Picture, list::ThumbAspect};
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let aspect = ThumbAspect::of_size(size.x, size.y);
    Picture::painter(crate::tl!("Preview"), aspect, |cx, rect| {
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        cx.with_draw(|draw| draw.texture(rect, texture.id(), uv));
    })
    .show_at(ui, rect);
}
