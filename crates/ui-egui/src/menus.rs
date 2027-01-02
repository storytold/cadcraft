//! Menus (in-window menu bar; the native macOS menu is built from the same tree), UI-only
//! commands and keyboard shortcuts.

use craft::ui::contract::{Props as _, Show as _};
use craft::ui::menu::{Menu, MenuBar, MenuItem, MenuTitle};
use serde_json::{Value, json};

use crate::{CadApp, Pick};

/// The top-level menus, in order.
pub const MENUS: &[&str] = &["File", "Edit", "View", "Insert", "Format", "Tools", "Draw", "Dimension", "Modify", "Window", "Help"];

/// The reference menu tree (feature names, four spaces per level): the order every menu lists
/// its items in. The same file is `cargo xtask parity`'s oracle.
const REFERENCE_TREE: &str = include_str!("../../../xtask/data/menu-catalog.txt");

/// A menu of the reference tree: its label and its items, in order.
struct Reference {
    label: &'static str,
    children: Vec<Reference>,
}

/// The reference tree's top-level menus.
fn reference() -> &'static [Reference] {
    static TREE: std::sync::OnceLock<Vec<Reference>> = std::sync::OnceLock::new();
    TREE.get_or_init(|| {
        // The menus being read, outermost first; a line closes every menu deeper than its indent.
        let mut open = vec![Reference { label: "", children: Vec::new() }];
        let close = |open: &mut Vec<Reference>| {
            if let Some(done) = open.pop()
                && let Some(parent) = open.last_mut()
            {
                parent.children.push(done);
            }
        };
        for line in REFERENCE_TREE.lines().filter(|l| !l.trim().is_empty()) {
            let depth = (line.len() - line.trim_start_matches(' ').len()) / 4;
            while open.len() > depth + 1 {
                close(&mut open);
            }
            open.push(Reference { label: line.trim(), children: Vec::new() });
        }
        while open.len() > 1 {
            close(&mut open);
        }
        open.pop().map(|root| root.children).unwrap_or_default()
    })
}

/// Whether our item `ours` is the reference's `theirs`. The reference names Undo by what it shows
/// at the moment, the last command ("Undo Group of commands" when the tree was read), not by a
/// fixed label.
fn same_item(ours: &str, theirs: &str) -> bool {
    ours == theirs || (ours == "Undo" && theirs.starts_with("Undo "))
}

/// Put `entries` in `reference`'s order: the items the reference lists first, as it lists them,
/// then the rest in registration order. Submenus the reference has are ordered the same way.
fn order(entries: &mut [Entry], reference: &[Reference]) {
    let position = |label: &str| reference.iter().position(|r| same_item(label, r.label)).unwrap_or(usize::MAX);
    entries.sort_by_key(|e| match e {
        Entry::Item { label, .. } | Entry::Sub { label, .. } => position(label),
    });
    for e in entries {
        if let Entry::Sub { label, children } = e
            && let Some(r) = reference.iter().find(|r| r.label == *label)
        {
            order(children, &r.children);
        }
    }
}

/// File ▸ Open Recent: one `ui.recent.<n>` item per recent file, then Clear Recent Files.
pub const OPEN_RECENT: &str = "Open Recent";
/// The last item of File ▸ Open Recent.
pub const CLEAR_RECENT: &str = "Clear Recent Files";
const RECENT_ITEM: &str = "ui.recent.";
pub const RECENT_CLEAR: &str = "ui.recent.clear";
/// Open a resource from the registered provider through the ordinary application command route.
pub const PROVIDER_RECENT_OPEN: &str = "ui.provider.open";

/// UI-only commands: (id, label, menu path, shortcut).
pub const UI_COMMANDS: &[(&str, &str, &[&str], Option<&str>)] = &[
    ("ui.spacemouse", "3D Mouse...", &["Tools", "3D Mouse..."], None),
    ("ui.spacemouse.calibrate", "Calibrate 3D Mouse", &[], None),
    ("ui.spacemouse.navigate", "3D Mouse Navigation", &[], None),
    ("ui.dock", "Arrange Panel", &[], None),
    ("ui.dock.reset", "Reset Panel Layout", &["Window", "Reset Panel Layout"], None),
    ("ui.open", "Open...", &[], Some("Cmd+O")),
    (PROVIDER_RECENT_OPEN, "Open Provider File", &[], None),
    ("ui.newtemplate", "New from Template...", &["File", "New from Template..."], None),
    ("ui.saveas", "Save As...", &[], None),
    ("ui.saveas.pick", "Save As (file picker)", &[], None),
    ("ui.sample", "Open Sample Drawing", &["Help", "Open Sample Drawing"], None),
    ("ui.toggle.toolsets", "Tool Sets", &["Window", "Tool Sets"], Some("Cmd+3")),
    ("ui.panel.properties", "Properties Inspector", &["Window", "Properties Inspector"], Some("Cmd+1")),
    ("ui.panel.layers", "Layers Palette", &["Window", "Layers Palette"], None),
    ("ui.panel.textstyles", "Text Style Manager", &["Window", "Text Style Manager"], None),
    ("ui.panel.linetypes", "Linetype Manager", &["Window", "Linetype Manager"], None),
    ("ui.toggle.quickcalc", "QuickCalc", &["Window", "QuickCalc"], Some("Cmd+8")),
    ("ui.panel.quickcalc", "QuickCalc", &[], None),
    ("ui.toggle.systemcursor", "Show System Cursor", &["View", "Accessibility", "Show System Cursor"], None),
    ("ui.toggle.layoutmode", "Layout Mode", &["View", "Layout Mode"], None),
    ("ui.animations.system", "Use System Setting", &["View", "Accessibility", "Animation Effects", "Use System Setting"], None),
    ("ui.animations.on", "On", &["View", "Accessibility", "Animation Effects", "On"], None),
    ("ui.animations.off", "Off", &["View", "Accessibility", "Animation Effects", "Off"], None),
    ("ui.animations", "Animation Effects", &[], None),
    ("ui.toggle.toolbar", "Tool Bar", &["Window", "Tool Bar"], None),
    ("ui.toggle.filetabs", "File Tab", &["Window", "File Tab"], None),
    ("ui.toggle.statusbar", "Status Bar", &["Window", "Status Bar"], None),
    ("ui.toggle.cmdline", "Command Line", &["Window", "Command Line"], Some("Cmd+9")),
    ("ui.toggle.viewcube", "ViewCube", &["View", "ViewCube", "On"], None),
    ("ui.toggle.ucsicon", "UCS Icon", &["View", "UCS Icon", "On"], None),
    ("ui.toggle.ucsicon.origin", "UCS Icon at Origin", &["View", "UCS Icon", "Origin"], None),
    ("ui.theme.system", "Use System Setting", &["View", "Interface Theme", "Use System Setting"], None),
    ("ui.theme.light", "Light", &["View", "Interface Theme", "Light"], None),
    ("ui.theme.dark", "Dark", &["View", "Interface Theme", "Dark"], None),
    ("ui.theme", "Interface Theme", &[], None),
    ("ui.saveformat.dxf", "DXF", &["File", "Default Save Format", "DXF"], None),
    ("ui.saveformat.dwg", "DWG", &["File", "Default Save Format", "DWG"], None),
    ("ui.saveformat", "Default Save Format", &[], None),
    ("ui.saveversion.2018", "Version 2018", &["File", "Default Save Format", "Version 2018"], None),
    ("ui.saveversion.2013", "Version 2013", &["File", "Default Save Format", "Version 2013"], None),
    ("ui.saveversion.2010", "Version 2010", &["File", "Default Save Format", "Version 2010"], None),
    ("ui.saveversion.2007", "Version 2007", &["File", "Default Save Format", "Version 2007"], None),
    ("ui.saveversion.2004", "Version 2004", &["File", "Default Save Format", "Version 2004"], None),
    ("ui.saveversion.2000", "Version 2000", &["File", "Default Save Format", "Version 2000"], None),
    ("ui.saveversion", "Default Save Version", &[], None),
    ("ui.toggle.menubar", "In-window Menu Bar", &["Window", "In-window Menu Bar"], None),
    ("ui.hidepalettes", "Hide Palettes", &["Window", "Hide Palettes"], None),
    ("ui.resetpalettes", "Reset Palettes", &["Window", "Reset Palettes"], None),
    ("ui.start", "Start", &["Window", "Start"], None),
    ("ui.dialog.layers", "Layer Properties Manager", &["Window", "Layers"], None),
    ("ui.dialog.blocks", "Blocks", &["Window", "Blocks"], None),
    (crate::blocks_palette::INSERT_DRAWING, "Drawing File...", &["Insert", "Drawing File..."], None),
    ("ui.dialog.qselect", "Quick Select...", &[], None),
    ("ui.dialog.parameters", "Parameters Manager", &["Window", "Parameters Manager"], None),
    ("ui.dialog.dsettings", "Drafting Settings...", &[], None),
    #[cfg(not(target_arch = "wasm32"))]
    ("ui.updates.check", "Check for Updates…", &["Help", "Check for Updates…"], None),
    ("ui.dialog.about", "About CADCraft", &["Help", "About CADCraft"], None),
    ("ui.dialog.commands", "Command Reference", &["Help", "CADCraft Help"], Some("F1")),
    ("ui.toggle.history", "Command History", &["Window", "Command History"], Some("F2")),
    ("ui.cmdline.lines", "Command Line History Lines", &[], None),
    ("ui.cmdline.width", "Command Line Width", &[], None),
    ("ui.cmdline.clear", "Clear Command History", &[], None),
    ("ui.dialog.language", "Interface Language", &["Edit", "Interface Language"], None),
    ("ui.dialog.find", "Find and Replace", &[], Some("Cmd+F")),
    ("ui.shortcuts", "Keyboard Shortcuts...", &["Tools", "Customize", "Keyboard Shortcuts..."], None),
    ("ui.language", "Language", &[], None),
    ("ui.noop", "", &[], None),
    ("ui.quit", "Quit CADCraft", &[], Some("Cmd+Q")),
];

pub fn is_ui_command(id: &str) -> bool {
    UI_COMMANDS.iter().any(|c| c.0 == id)
}

/// Run a UI-only command. `None` if `id` isn't one.
pub fn run_ui_command(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let result = crate::i18n::with_language(app.language(), || run_ui_command_inner(app, id, params));
    crate::layers::clear_inactive_delete_alert(app);
    result
}

fn route_ui_subsystems(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if let Some(result) = crate::spacemouse::route(app, id, params) {
        return Some(result);
    }
    if let Some(r) = crate::xrefs::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::blocks_palette::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::attedit::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::bedit::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::link_open::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::wblock::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::paste_special::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::layout_template::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = export_layout(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::attdefdlg::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::managers::route(app, id, params) {
        return Some(r);
    }
    if id == "ui.shortcuts" {
        return Some(crate::keys::command(app, params));
    }
    if matches!(id, "ui.dock" | "ui.dock.reset") {
        return Some(crate::docking::command(app, id == "ui.dock.reset", params));
    }
    if matches!(id, "ui.panel.properties" | "ui.panel.layers") {
        let panel = if id == "ui.panel.properties" { "properties" } else { "layers" };
        return Some(crate::docking::command(app, false, &json!({"operation":"open", "panel":panel})));
    }
    if id == "ui.toggle.quickcalc" {
        return Some(crate::palettes::quickcalc::toggle(app));
    }
    // Explicit opens remain idempotent; typed QUICKCALC with JSON parameters uses the engine's CAL alias.
    if id == "ui.panel.quickcalc" || (matches!(id, "quickcalc" | "qc") && params.is_null()) {
        return Some(crate::palettes::quickcalc::open(app));
    }
    // Typed or from a menu (no parameters): LAYWALK starts the command and opens its window.
    // -LAYWALK stays on the command line, and JSON calls keep the JSON form.
    if id == "laywalk" && params.is_null() {
        crate::laywalkdlg::open(app);
        return Some(Ok(Value::Null));
    }
    if let Some(r) = crate::plotstyles::route(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::options::route(app, id, params) {
        return Some(r);
    }
    None
}

/// EXPORTLAYOUT from the menu or typed: pick the new drawing's file, then the command writes
/// it and asks whether to open it. Without a picker (the web), or with no layout to export,
/// the command line asks or says why not.
fn export_layout(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != "exportlayout" || !params.is_null() || app.session.state().is_err() {
        return None;
    }
    let (layout, name) = cadcraft_engine::cmd::suggested_export(&app.session)?;
    let was_prompting = app.session.prompting();
    app.pick_then(Pick::Save(name), move |app, path| {
        if cadcraft_engine::cmd::suggested_export(&app.session).is_none_or(|(now, _)| now != layout) {
            return Err(crate::tf!(
                "EXPORTLAYOUT: another layout than \"{layout}\" was made current while the file dialog was open; run it again.",
                layout = layout
            ));
        }
        // The dialog asked before giving a file that is there. It did not for a name the
        // command changes: one without an extension, or with spaces or quotes at an end.
        let replace = cadcraft_engine::cmd::keeps_export_path(&path) && std::path::Path::new(&path).exists();
        app.start_after_pick("exportlayout", was_prompting)?;
        app.session.input(cadcraft_engine::Input::Text(path)).map_err(|e| e.to_string())?;
        if replace && cadcraft_engine::cmd::asks_to_replace(&app.session) {
            app.session.input(cadcraft_engine::Input::Keyword("Yes".into())).map_err(|e| e.to_string())?;
        }
        // Refused, it asks for another name. The name came from the dialog, so end it and
        // say why where it shows with the command history closed too.
        if app.session.current_prompt().is_some_and(|p| p.keywords.is_empty()) {
            let why = app.session.log.last().cloned().unwrap_or_default();
            app.session.cancel();
            app.set_status(why);
        }
        Ok(Value::Null)
    })
}

fn run_recent_file_command(app: &mut CadApp, id: &str) -> Option<Result<Value, String>> {
    if id == RECENT_CLEAR {
        app.ui.recent_files.clear();
        return Some(Ok(Value::Null));
    }
    if let Some(i) = id.strip_prefix(RECENT_ITEM).and_then(|n| n.parse::<usize>().ok()) {
        let Some(path) = app.ui.recent_files.get(i).cloned() else { return Some(Err(format!("no recent file {i}"))) };
        app.open_path(std::path::Path::new(&path));
        return Some(Ok(Value::Null));
    }
    None
}

fn run_provider_file_command(app: &mut CadApp, id: &str, params: &Value, no_path: bool) -> Option<Result<Value, String>> {
    let result = match id {
        PROVIDER_RECENT_OPEN => crate::file_provider_app::open_recent(app, params),
        "ui.saveas" | "saveas" if no_path && app.file_providers.enabled() => match suggested_save_format(params, crate::SaveFormat::Dxf) {
            Ok(crate::SaveFormat::Dxf) => crate::file_provider_app::save(app, true),
            Ok(crate::SaveFormat::Dwg) => return None,
            Err(error) => Err(error),
        },
        _ => return None,
    };
    Some(result)
}

fn run_preference_command(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let r = match id {
        "ui.theme.system" | "ui.theme.light" | "ui.theme.dark" => {
            let pref = crate::theme::ThemePref::parse(id.trim_start_matches("ui.theme.")).unwrap_or_default();
            set_theme(app, pref)
        }
        // `{"theme": "system"|"light"|"dark"}` sets the choice; without it, reports it.
        "ui.theme" => match params.get("theme").and_then(Value::as_str) {
            Some(name) => match crate::theme::ThemePref::parse(name) {
                Some(pref) => set_theme(app, pref),
                None => Err(format!("unknown theme \"{name}\" (system, light or dark)")),
            },
            None => Ok(theme_json(app)),
        },
        "ui.animations.system" | "ui.animations.on" | "ui.animations.off" => {
            let pref = crate::animation::AnimationPref::parse(id.trim_start_matches("ui.animations.")).unwrap_or_default();
            Ok(set_animations(app, pref))
        }
        // `{"animations": "system"|"on"|"off"}` sets the choice; without it, reports it.
        "ui.animations" => match params.get("animations").and_then(Value::as_str) {
            Some(name) => match crate::animation::AnimationPref::parse(name) {
                Some(pref) => Ok(set_animations(app, pref)),
                None => Err(format!("unknown animations choice \"{}\" (system, on or off)", name.chars().take(40).collect::<String>())),
            },
            None => Ok(animations_json(app)),
        },
        "ui.saveformat.dxf" | "ui.saveformat.dwg" => {
            let format = crate::SaveFormat::parse(id.trim_start_matches("ui.saveformat.")).unwrap_or_default();
            Ok(set_save_format(app, format))
        }
        // `{"format": "dxf"|"dwg"}` sets the default save format for new drawings; without it,
        // reports it.
        "ui.saveformat" => match params.get("format").and_then(Value::as_str) {
            Some(name) => match crate::SaveFormat::parse(name) {
                Some(format) => Ok(set_save_format(app, format)),
                None => Err(format!("unknown save format \"{name}\" (dxf or dwg)")),
            },
            None => Ok(json!({ "saveFormat": app.ui.save_format.as_str() })),
        },
        // `{"version": "2000"…"2018"}` sets the version Save As and Export write; without it,
        // reports it.
        id if id.starts_with("ui.saveversion") => {
            let name = id
                .strip_prefix("ui.saveversion.")
                .map(str::to_string)
                .or_else(|| params.get("version").map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)));
            match name {
                Some(name) => match crate::SaveVersion::parse(&name) {
                    Some(v) => {
                        app.ui.save_version = v.year().to_string();
                        app.session.echo(crate::tf!("Save As and Export will write DXF and DWG files as version {version}", version = v));
                        Ok(json!({ "saveVersion": app.ui.save_version }))
                    }
                    None => Err(format!("unknown version \"{}\" (2000, 2004, 2007, 2010, 2013 or 2018)", name.chars().take(40).collect::<String>())),
                },
                None => Ok(json!({ "saveVersion": app.ui.save_version })),
            }
        }
        _ => return None,
    };
    Some(r)
}

fn run_ui_toggle_command(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let toggle = |b: &mut bool, p: &Value| {
        *b = p.get("on").and_then(Value::as_bool).unwrap_or(!*b);
    };
    let result = match id {
        "ui.toggle.toolsets" => {
            if params.get("on").and_then(Value::as_bool) == Some(true) {
                return Some(crate::docking::command(app, false, &json!({"operation":"open", "panel":"toolSets"})));
            }
            toggle(&mut app.ui.show_toolsets, params);
            Ok(Value::Null)
        }
        "ui.toggle.palettes" => {
            toggle(&mut app.ui.show_palettes, params);
            Ok(Value::Null)
        }
        "ui.toggle.toolbar" => {
            toggle(&mut app.ui.show_toolbar, params);
            Ok(Value::Null)
        }
        "ui.toggle.filetabs" => {
            toggle(&mut app.ui.show_file_tabs, params);
            Ok(Value::Null)
        }
        "ui.toggle.statusbar" => {
            toggle(&mut app.ui.show_status_bar, params);
            Ok(Value::Null)
        }
        "ui.toggle.cmdline" => {
            toggle(&mut app.ui.show_command_line, params);
            Ok(Value::Null)
        }
        "ui.toggle.layoutmode" => {
            toggle(&mut app.canvas.layout.on, params);
            Ok(Value::Null)
        }
        "ui.toggle.systemcursor" => {
            toggle(&mut app.ui.system_cursor, params);
            Ok(Value::Null)
        }
        "ui.toggle.viewcube" => {
            toggle(&mut app.ui.show_viewcube, params);
            Ok(Value::Null)
        }
        // UCSICON's bits, through its command: 1 shown, 2 at the UCS origin.
        "ui.toggle.ucsicon" | "ui.toggle.ucsicon.origin" => {
            // The icon is a setting of the drawing: with none open there is nothing to toggle.
            if app.session.doc().is_err() {
                return Some(Err("No drawing open.".into()));
            }
            let (key, bit) = if id == "ui.toggle.ucsicon" { ("on", 1) } else { ("origin", 2) };
            let mut on = app.session.ucsicon_bits() & bit != 0;
            toggle(&mut on, params);
            app.run("ucsicon", json!({ key: on }))
        }
        "ui.toggle.menubar" => {
            toggle(&mut app.ui.in_window_menu, params);
            Ok(Value::Null)
        }
        "ui.toggle.history" | "textscr" => {
            let open = json!({"on": true});
            toggle(&mut app.cmd.expanded, if id == "textscr" { &open } else { params });
            Ok(json!({ "on": app.cmd.expanded }))
        }
        _ => return None,
    };
    Some(result)
}

/// Why Bangla stays English, naming only fonts `theme::bangla_font` looks for on this system. The web
/// build embeds no Bangla face and cannot read installed fonts, so installing one would not help.
const NO_BANGLA_FONT: &str = if cfg!(target_arch = "wasm32") {
    "The web version has no Bangla font, so the interface stays in English. Use the desktop app for Bangla."
} else if cfg!(windows) {
    "No Bangla font is installed, so the interface stays in English. Install one (Nirmala UI or Vrinda) and restart CADCraft to use Bangla."
} else if cfg!(target_os = "macos") {
    "No Bangla font is installed, so the interface stays in English. Install one (Kohinoor Bangla or Bangla MN) and restart CADCraft to use Bangla."
} else {
    "No Bangla font is installed, so the interface stays in English. Install one (Noto Sans Bengali or Lohit Bengali) and restart CADCraft to use Bangla."
};

const NO_THAI_FONT: &str = if cfg!(target_arch = "wasm32") {
    "The web version has no Thai font, so the interface stays in English. Use the desktop app for Thai."
} else if cfg!(windows) {
    "No Thai font is installed, so the interface stays in English. Install one (Leelawadee UI or Tahoma) and restart CADCraft to use Thai."
} else if cfg!(target_os = "macos") {
    "No Thai font is installed, so the interface stays in English. Install one (Thonburi or Ayuthaya) and restart CADCraft to use Thai."
} else {
    "No Thai font is installed, so the interface stays in English. Install one (Noto Sans Thai or Loma) and restart CADCraft to use Thai."
};

pub(crate) const NO_JAPANESE_FONT: &str = if cfg!(target_arch = "wasm32") {
    "This web build has no Japanese font that covers the interface, so it stays in English. Use the desktop app for Japanese."
} else if cfg!(windows) {
    "CADCraft found no Japanese font that covers the interface, so it stays in English. Install one (Yu Gothic or Meiryo) and restart CADCraft to use Japanese."
} else if cfg!(target_os = "macos") {
    "CADCraft found no Japanese font that covers the interface, so it stays in English. Install one (Hiragino Sans) and restart CADCraft to use Japanese."
} else {
    "CADCraft found no Japanese font that covers the interface, so it stays in English. Install one (Noto Sans CJK JP or IPA Gothic) and restart CADCraft to use Japanese."
};

/// Warn in the status bar when the chosen interface language cannot be shown for lack of a
/// font, so every route that sets it (`ui.language`, Options, `ui.set`) says why the
/// interface stays English instead of failing silently.
pub(crate) fn warn_if_language_font_missing(app: &mut CadApp) {
    let requested = app.ui.interface_language.resolve(&app.system_languages);
    // A language without a catalog yet (Dutch, European Portuguese) shows English for lack of
    // strings, not of a font, so no font message applies.
    if requested != "en" && crate::i18n::has_catalog(requested) && app.language() == "en" {
        app.set_status(match requested {
            "ko" => {
                "No font covers the Korean interface, so it stays in English. Install a Hangul font (Malgun Gothic or Nanum Gothic), or build with a Hang/Kore craft-fonts face."
            }
            "vi" => {
                "No installed interface font has the Vietnamese letters, so the interface stays in English. Install one that does (Segoe UI, Arial, DejaVu Sans or Noto Sans) to use Vietnamese."
            }
            "ar" => "No Arabic font is installed, so the interface stays in English. Install one (Noto Sans Arabic, for example) to use Arabic.",
            "he" => "No Hebrew font is installed, so the interface stays in English. Install one (Noto Sans Hebrew, for example) to use Hebrew.",
            "ka" => "This build has no Georgian font, so the interface stays in English. Build with craft-fonts (its Geor face) to use Georgian.",
            "ta" => "No Tamil font is installed, so the interface stays in English. Install one (Noto Sans Tamil or Lohit Tamil, for example) to use Tamil.",
            "bn" => NO_BANGLA_FONT,
            "th" => NO_THAI_FONT,
            "ja" => NO_JAPANESE_FONT,
            _ => "No Chinese font is installed, so the interface stays in English. Install one (Noto Sans CJK, for example) to use Chinese.",
        });
    } else if app.status.as_ref().is_some_and(|(message, _)| message == NO_JAPANESE_FONT) {
        app.status = None;
    }
}

fn run_language_command(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != "ui.language" {
        return None;
    }
    let Some(preference) = params.get("lang").and_then(Value::as_str).and_then(crate::i18n::Preference::parse) else {
        return Some(Err(format!("language must be {}", crate::i18n::Preference::codes())));
    };
    app.ui.interface_language = preference;
    warn_if_language_font_missing(app);
    let mut report = json!({"interfaceLanguage": preference.code(), "shown": app.language()});
    if let Some(warning) = app.japanese_font_warning() {
        report["languageWarning"] = json!(warning);
    }
    Some(Ok(report))
}

fn run_close_command(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        "close" if params.is_null() => {
            app.request_close(None);
            Some(Ok(Value::Null))
        }
        "closeall" if params.is_null() => {
            app.request_close_all();
            Some(Ok(Value::Null))
        }
        _ => None,
    }
}

fn should_pick_file_path(id: &str, params: &Value) -> bool {
    if id.starts_with("ui.") { params.is_null() || (params.get("path").is_none() && params.get("data").is_none()) } else { params.is_null() }
}

/// A user's QSAVE: a drawing with no file yet picks one, and saving over a file that would lose
/// content asks first ([`crate::save_loss`]), then saving over a file another program changed
/// ([`crate::save_changed`]). `None` lets the engine save. JSON calls carry params and never get
/// here; they report the loss in their result, and the engine refuses the changed file.
fn user_qsave(app: &mut CadApp) -> Option<Result<Value, String>> {
    if app.file_providers.enabled() {
        return Some(crate::file_provider_app::save(app, false));
    }
    if app.session.state().is_ok_and(|s| s.path.is_none()) {
        return run_ui_command(app, "ui.saveas.pick", &Value::Null);
    }
    if app.hold_lossy_save() {
        return Some(Ok(Value::Null));
    }
    let path = app.session.state().ok().and_then(|s| s.path.clone())?;
    app.hold_changed_save(&path, crate::save_changed::Save::Qsave).then_some(Ok(Value::Null))
}

fn run_settings_and_close_command(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if let Some(result) = run_preference_command(app, id, params) {
        return Some(result);
    }
    if let Some(result) = run_ui_toggle_command(app, id, params) {
        return Some(result);
    }
    if let Some(result) = run_language_command(app, id, params) {
        return Some(result);
    }
    if let Some(result) = run_close_command(app, id, params) {
        return Some(result);
    }
    None
}

fn open_sample(app: &mut CadApp) -> Result<Value, String> {
    let d = cadcraft_engine::sample::default_sample();
    app.session.open_drawing(d, "Bracket", None);
    app.session.state_mut().map_err(|e| e.to_string())?.request_first_frame_fit();
    app.ui.start_tab = false;
    Ok(Value::Null)
}

/// The Save As dialog (file type, version, binary DXF), opened on the suggested `format` or the
/// default save format.
fn open_saveas_dialog(app: &mut CadApp, params: &Value) -> Result<Value, String> {
    let format = suggested_save_format(params, app.ui.save_format)?;
    crate::saveas::open(app);
    if let Some(state) = app.saveas.as_mut() {
        state.file_type = match format {
            crate::SaveFormat::Dxf => crate::saveas::FileType::Dxf,
            crate::SaveFormat::Dwg => crate::saveas::FileType::Dwg,
        };
    }
    Ok(Value::Null)
}

/// Typed or menu-invoked (no parameters), these open or close their dialogs; with parameters they
/// are not handled here, and the engine runs the command.
fn run_typed_dialog_command(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let r = match id {
        "units" | "un" if params.is_null() => {
            app.ui.dialog = Some("units".into());
            Ok(Value::Null)
        }
        "parameters" | "par" if params.is_null() => {
            app.ui.dialog = Some("parameters".into());
            Ok(Value::Null)
        }
        "parametersclose" if params.is_null() => {
            if app.ui.dialog.as_deref() == Some("parameters") {
                app.ui.dialog = None;
            }
            Ok(Value::Null)
        }
        "dsettings" | "ds" | "se" if params.is_null() => {
            app.ui.dialog = Some("dsettings".into());
            Ok(Value::Null)
        }
        // Typed or from a menu (no parameters): the Hatch and Gradient dialog (HPDLGMODE 1) and the
        // Hatch Edit dialog. -HATCH, -HATCHEDIT and JSON calls keep the command line and the JSON form.
        "hatch" | "h" | "bh" | "gradient" | "gd" if params.is_null() && crate::hatchdlg::dialog_on(app) => {
            crate::hatchdlg::open_create(app, matches!(id, "gradient" | "gd"));
            Ok(Value::Null)
        }
        // Typed or from a menu (no parameters): ARRAYRECT and ARRAYPOLAR start the real command and
        // open the Array window on it. ARRAY and -ARRAY stay on the command line, and JSON calls
        // keep the JSON form.
        "arrayrect" if params.is_null() && app.session.state().is_ok() => {
            crate::arraydlg::open(app, cadcraft_engine::ArrayLiveKind::Rectangular);
            Ok(Value::Null)
        }
        "arraypolar" if params.is_null() && app.session.state().is_ok() => {
            crate::arraydlg::open(app, cadcraft_engine::ArrayLiveKind::Polar);
            Ok(Value::Null)
        }
        _ => return None,
    };
    Some(r)
}

fn run_ui_command_inner(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if let Some(result) = route_ui_subsystems(app, id, params) {
        return Some(result);
    }
    // When a file command should ask for a file. The `ui.*` commands are the pickers; the engine's
    // OPEN/SAVEAS/QSAVE ask only when typed or chosen from a menu (no parameters), so JSON calls
    // never open a picker.
    let no_path = should_pick_file_path(id, params);
    if let Some(result) = run_recent_file_command(app, id) {
        return Some(result);
    }
    if let Some(result) = run_settings_and_close_command(app, id, params) {
        return Some(result);
    }
    if let Some(result) = run_provider_file_command(app, id, params, no_path) {
        return Some(result);
    }
    // FIND typed, or chosen from Edit ▸ Find..., opens the window; a JSON call carries `find`
    // and falls through to the engine, so scripts, LISP and the MCP server keep their answer.
    if id == "find" && params.is_null() {
        app.ui.dialog = Some("find".to_string());
        return Some(Ok(Value::Null));
    }
    let r = match id {
        "ui.open" | "open" if no_path => app
            .pick_then_open(Pick::Open, |app, p| {
                let path = std::path::Path::new(&p);
                if crate::is_lisp_file(path) {
                    app.open_path(path);
                } else {
                    // The person at the window chose the drawing, also when an agent asked for the dialog.
                    cadcraft_engine::file_access::confine(None, || app.open_path(path));
                }
                Ok(Value::Null)
            })
            .unwrap_or(Ok(Value::Null)),
        // APPLOAD typed or chosen from a menu: the `.lsp` file picker, starting where the last
        // one came from. JSON calls carry `path` and never open one. A picked file is loaded as a
        // typed name is, through the interactive command, so a routine it starts that asks for a
        // point waits for it; on the web (no file system) it says to drop the file instead.
        "appload" | "ap" if params.is_null() => {
            if app.services.no_file_system {
                let hint = "APPLOAD: there is no file system here; drop a .lsp file on the window to load it";
                app.session.echo(hint.to_string());
                app.set_status(hint);
                return Some(Ok(Value::Null));
            }
            let dir = app.ui.last_lisp_dir.clone().unwrap_or_default();
            let was_prompting = app.session.prompting();
            return app.pick_then(Pick::Lisp(dir), move |app, path| {
                if let Some(dir) = std::path::Path::new(&path).parent().and_then(std::path::Path::to_str).filter(|d| !d.is_empty()) {
                    app.ui.last_lisp_dir = Some(dir.to_string());
                }
                app.start_after_pick("appload", was_prompting)?;
                app.cmdline(&path);
                Ok(Value::Null)
            });
        }
        // Pick a template (.dwt or .dxf) and start a new drawing from it.
        "ui.newtemplate" => app
            .pick_then_open(Pick::Open, |app, p| app.session.execute("new", &json!({ "template": p })).map_err(|e| e.to_string()))
            .unwrap_or(Ok(Value::Null)),
        // RECOVER from the menu or typed: pick the file. Without a picker the engine asks for the
        // file name on the command line.
        "recover" if no_path && app.services.pick_open.is_some() => app
            .pick_then_open(Pick::Open, |app, p| {
                let r = app.run("recover", json!({ "path": p }));
                app.opened(r);
                Ok(Value::Null)
            })
            .unwrap_or(Ok(Value::Null)),
        // Save As from the menu, the tool bar, a shortcut or typed: the Save As dialog (file type,
        // version, binary DXF) before the host's file picker.
        "ui.saveas" | "saveas" if no_path => open_saveas_dialog(app, params),
        // The picker alone, in the default format and version: QSAVE of a drawing with no file
        // yet, and the close prompt's Save, which must finish in this call.
        "ui.saveas.pick" if no_path => {
            let title = app.session.state().map(|s| s.title.clone()).ok();
            // `format` ("dxf" or "dwg") is only this dialog's suggestion. Without it, Save As uses
            // the user's default format, and neither call changes that default.
            let format = match suggested_save_format(params, app.ui.save_format) {
                Ok(format) => format,
                Err(e) => return Some(Err(e)),
            };
            let name = format.suggested_name(title.as_deref());
            // Bound to this drawing: the answer saves it, not whichever drawing is active then.
            app.pick_then(Pick::Save(name), move |app, p| {
                // A picked `.dxf` or `.dwg` is the format written, as the picker's file type says;
                // any other name (`plan`, `plan.v2`) gets the default format's extension.
                let typed = std::path::Path::new(&p).extension().and_then(|e| e.to_str()).and_then(crate::SaveFormat::parse);
                let p = match typed {
                    Some(_) => p,
                    None => crate::saveas::destination(&p, format.as_str()).inspect_err(|e| app.session.echo(e.clone()))?,
                };
                let params = crate::exchange::version_params(&app.ui, &p);
                // Onto the drawing's own file, which another program changed: ask first.
                if app.hold_changed_save(&p, crate::save_changed::Save::SaveAs(params.clone())) {
                    return Ok(Value::Null);
                }
                app.session.execute("saveas", &params).map_err(|e| e.to_string())
            })
            .unwrap_or(Ok(Value::Null))
        }
        "qsave" if no_path => return user_qsave(app),
        "ui.sample" => open_sample(app),
        "export" | "exp" | "import" | "imp" | "pdfimport" | "pdfi" | "publish" | "preview" | "pre"
            if params.is_null() && app.session.state().is_ok() =>
        {
            return Some(crate::exchange::route(app, id));
        }
        "ui.hidepalettes" => {
            app.ui.show_palettes = false;
            app.ui.show_toolsets = false;
            Ok(Value::Null)
        }
        "ui.resetpalettes" => {
            let (menu, theme, interface_language, save_format) = (app.ui.in_window_menu, app.ui.theme, app.ui.interface_language, app.ui.save_format);
            let (animations, save_version) = (app.ui.animations, std::mem::take(&mut app.ui.save_version));
            let system_cursor = app.system_cursor_default;
            // The user's shortcuts and import folder are preferences, not palette layout.
            let (shortcuts, last_pgp_dir) = (std::mem::take(&mut app.ui.shortcuts), app.ui.last_pgp_dir.take());
            app.ui = crate::UiState {
                in_window_menu: menu,
                theme,
                animations,
                interface_language,
                save_format,
                save_version,
                system_cursor,
                shortcuts,
                last_pgp_dir,
                ..Default::default()
            };
            Ok(Value::Null)
        }
        "ui.start" => {
            app.ui.start_tab = true;
            Ok(Value::Null)
        }
        // The expanded command history (AutoCAD's text window; TEXTSCR opens it).
        "ui.cmdline.lines" => {
            if let Some(n) = params.get("lines").and_then(Value::as_u64) {
                app.ui.history_lines = n.min(crate::cmdline::MAX_LINES as u64) as usize;
            }
            Ok(json!({ "lines": app.ui.history_lines }))
        }
        // The floating command line's width in points; null: it follows the drawing area's.
        "ui.cmdline.width" => {
            match params.get("width") {
                Some(Value::Null) => app.ui.cmdline_width = None,
                Some(w) => match w.as_f64().and_then(crate::cmdline::valid_width) {
                    Some(w) => app.ui.cmdline_width = Some(w),
                    None => return Some(Err("width must be a number or null".into())),
                },
                None => {}
            }
            Ok(json!({ "width": app.ui.cmdline_width }))
        }
        "ui.cmdline.clear" => {
            app.session.log.clear();
            Ok(Value::Null)
        }
        "ui.dialog.language"
        | "ui.dialog.layers"
        | "ui.dialog.dsettings"
        | "ui.dialog.about"
        | "ui.dialog.commands"
        | "ui.dialog.qselect"
        | "ui.dialog.parameters"
        | "ui.dialog.find" => {
            app.ui.dialog = Some(id.trim_start_matches("ui.dialog.").to_string());
            Ok(Value::Null)
        }
        #[cfg(not(target_arch = "wasm32"))]
        "ui.updates.check" => {
            crate::updates_ui::check_now(app);
            Ok(Value::Null)
        }
        "ui.dialog.close" => {
            app.window_colors_open = false;
            app.ui.dialog = None;
            Ok(Value::Null)
        }
        "ui.quit" => {
            app.quit_requested = true;
            Ok(Value::Null)
        }
        "ui.noop" => Ok(Value::Null),
        // From a menu or typed, closing asks about unsaved changes; JSON calls close without asking.
        "layer" | "la" | "layers" if params.is_null() => {
            app.ui.dialog = Some("layers".into());
            Ok(Value::Null)
        }
        // Typed or menu-invoked (no parameters) these open their dialogs; JSON calls run the command.
        "qselect" | "qs" if params.is_null() => {
            app.ui.dialog = Some("qselect".into());
            Ok(Value::Null)
        }
        // Typed or from a menu (no parameters): ARRAYEDIT starts the command and opens the Array
        // window on it (edit mode: only Exit). JSON calls keep the JSON form.
        "arrayedit" if params.is_null() && app.session.state().is_ok() => {
            crate::arraydlg::open_edit(app);
            Ok(Value::Null)
        }
        // Typed or from a menu (no parameters): IMAGEADJUST starts the command and opens the Adjust
        // Image window on it. -IMAGEADJUST stays on the command line, and JSON calls keep the JSON
        // form.
        "imageadjust" | "iad" if params.is_null() && app.session.state().is_ok() => {
            crate::imagedlg::open(app);
            Ok(Value::Null)
        }
        // Typed or from the Tools menu: the Command Aliases dialog. JSON calls keep the JSON form.
        "rename" | "ren" if params.is_null() && app.session.doc().is_ok() => {
            crate::renamedlg::open(app);
            Ok(Value::Null)
        }
        "aliasedit" if params.is_null() => {
            crate::aliasdlg::open(app);
            Ok(Value::Null)
        }
        "hatchedit" | "he" if params.is_null() && app.session.state().is_ok() => {
            crate::hatchdlg::open_edit(app);
            Ok(Value::Null)
        }
        "properties" | "pr" | "props" | "ch" if params.is_null() => {
            crate::docking::command(app, false, &json!({"operation":"open", "panel":"properties"}))
        }
        _ => return run_typed_dialog_command(app, id, params),
    };
    Some(r)
}

/// The format a Save dialog suggests: `format` when the call names `dxf` or `dwg`, otherwise the
/// user's default. Naming one does not change the default.
fn suggested_save_format(params: &Value, default: crate::SaveFormat) -> Result<crate::SaveFormat, String> {
    let Some(v) = params.get("format").filter(|v| !v.is_null()) else { return Ok(default) };
    let Some(name) = v.as_str() else { return Err("save format must be \"dxf\" or \"dwg\"".into()) };
    crate::SaveFormat::parse(name).ok_or_else(|| {
        let shown: String = name.chars().take(40).collect();
        format!("unknown save format \"{shown}\" (dxf or dwg)")
    })
}

fn set_save_format(app: &mut CadApp, format: crate::SaveFormat) -> Value {
    app.ui.save_format = format;
    app.session.echo(format!("Save As will suggest {}", format.as_str().to_ascii_uppercase()));
    json!({ "saveFormat": format.as_str() })
}

fn set_theme(app: &mut CadApp, pref: crate::theme::ThemePref) -> Result<Value, String> {
    app.ui.theme = pref;
    Ok(theme_json(app))
}

/// The theme choice and, for an explicit choice, the theme it shows (System resolves on the next
/// frame against the OS appearance; see `ui.inspect` → `theme`).
fn theme_json(app: &CadApp) -> Value {
    let shown = match app.ui.theme {
        crate::theme::ThemePref::System => app.shown_theme(),
        p => p.resolve(None),
    };
    json!({ "theme": app.ui.theme.as_str(), "shown": if shown == egui::Theme::Light { "light" } else { "dark" } })
}

fn set_animations(app: &mut CadApp, pref: crate::animation::AnimationPref) -> Value {
    app.ui.animations = pref;
    let shown = if app.shows_animations() { "on" } else { "off" };
    app.session.echo(match pref {
        crate::animation::AnimationPref::System => format!("Animation effects follow the system setting ({shown})"),
        _ => format!("Animation effects are {shown}"),
    });
    animations_json(app)
}

/// The animation effects choice and whether the interface animates with it (System resolves
/// against the OS setting).
fn animations_json(app: &CadApp) -> Value {
    json!({ "animations": app.ui.animations.as_str(), "shown": app.shows_animations() })
}

/// A menu entry.
#[derive(Clone, Debug)]
pub enum Entry {
    Item { label: String, id: String, shortcut: Option<String>, enabled: bool },
    Sub { label: String, children: Vec<Entry> },
}

/// The full menu tree from the command registry plus UI commands, in registration order.
pub fn tree(app: &CadApp) -> Vec<(String, Vec<Entry>)> {
    let mut out: Vec<(String, Vec<Entry>)> = MENUS.iter().map(|m| (m.to_string(), Vec::new())).collect();
    let user = &app.ui.shortcuts;
    let mut add = |path: &[&str], label: &str, id: &str, shortcut: Option<&str>, enabled: bool| {
        let Some((top, rest)) = path.split_first() else { return };
        let Some((_, entries)) = out.iter_mut().find(|(m, _)| m == top) else { return };
        let mut cur = entries;
        let n = rest.len();
        for (i, seg) in rest.iter().enumerate() {
            if i + 1 == n {
                cur.push(Entry::Item {
                    label: if seg.is_empty() { label.to_string() } else { seg.to_string() },
                    id: id.to_string(),
                    shortcut: crate::keys::shown(user, id, shortcut),
                    enabled,
                });
            } else {
                let pos = cur.iter().position(|e| matches!(e, Entry::Sub { label, .. } if label == seg));
                let idx = match pos {
                    Some(p) => p,
                    None => {
                        cur.push(Entry::Sub { label: seg.to_string(), children: Vec::new() });
                        cur.len() - 1
                    }
                };
                let Some(Entry::Sub { children, .. }) = cur.get_mut(idx) else { return };
                cur = children;
            }
        }
    };
    for c in cadcraft_engine::command_specs() {
        if !c.menu.is_empty() {
            let enabled = crate::clipboard::offered(&app.session, c);
            add(c.menu, c.label, c.id, c.shortcut, enabled);
            if c.id == "rename" {
                add(&["Modify", ""], c.label, c.id, c.shortcut, enabled);
            }
        }
    }
    for (id, label, menu, sc) in UI_COMMANDS {
        if !menu.is_empty() {
            // The UCS icon is a setting of the drawing: off the menu's reach when none is open.
            let enabled = !id.starts_with("ui.toggle.ucsicon") || app.session.doc().is_ok();
            add(menu, label, id, *sc, enabled);
        }
    }
    // File ▸ Exit runs `ui.quit`, as closing the window does: unsaved drawings are asked about
    // first. macOS has Quit in its app menu, and a browser page has no window to close (#4352).
    if cfg!(not(any(target_os = "macos", target_arch = "wasm32"))) {
        add(&["File", "Exit"], "Exit", "ui.quit", None, true);
    }
    if let Some((_, file)) = out.iter_mut().find(|(m, _)| m == "File") {
        let at = file.iter().position(|e| matches!(e, Entry::Item { id, .. } if id == "open")).map_or(0, |i| i + 1);
        file.insert(at, Entry::Sub { label: OPEN_RECENT.into(), children: recent_entries(app) });
    }
    for (menu, entries) in &mut out {
        if let Some(r) = reference().iter().find(|r| r.label == menu) {
            order(entries, &r.children);
        }
    }
    out
}

/// The items of File ▸ Open Recent: the recent files by name, newest first, then Clear Recent Files.
pub fn recent_entries(app: &CadApp) -> Vec<Entry> {
    let mut entries: Vec<Entry> = app
        .ui
        .recent_files
        .iter()
        .enumerate()
        .map(|(i, path)| Entry::Item { label: file_name(path), id: format!("{RECENT_ITEM}{i}"), shortcut: None, enabled: true })
        .collect();
    let enabled = !app.ui.recent_files.is_empty();
    entries.push(Entry::Item { label: CLEAR_RECENT.into(), id: RECENT_CLEAR.into(), shortcut: None, enabled });
    entries
}

/// The file name of `path` (the whole path when it has none).
pub(crate) fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().to_string())
}

/// Turn a registry shortcut ("Cmd+Shift+Z") into the form shown on this platform: macOS symbols ("⇧⌘Z") or
/// Windows/Linux text ("Ctrl+Shift+Z"). `mac` comes from the runtime OS (`ctx.os()`), so the web build is right too.
pub(crate) fn shortcut_label(s: &str, mac: bool) -> String {
    if !mac {
        return s.replace("Cmd+", "Ctrl+");
    }
    let shift = if s.contains("Shift+") { "⇧" } else { "" };
    let cmd = if s.contains("Cmd+") { "⌘" } else { "" };
    format!("{shift}{cmd}{}", s.replace("Cmd+", "").replace("Shift+", ""))
}

/// The native menu and the in-window and context menus share the command tree.
/// Escape literal ampersands in labels and filenames before Craft parses access keys.
pub(crate) fn entry_ui(ui: &mut egui::Ui, entry: &Entry, clicked: &mut Option<String>) {
    match entry {
        Entry::Item { label, id, shortcut, enabled } => {
            let mut row = MenuItem::new(crate::i18n::t(label).replace('&', "&&")).enabled(*enabled);
            if let Some(shortcut) = shortcut {
                row = row.shortcut(shortcut_label(shortcut, ui.ctx().os().is_mac()));
            }
            if row.show(ui).ran {
                *clicked = Some(id.clone());
            }
        }
        Entry::Sub { label, children } => {
            Menu::submenu_row(ui, crate::i18n::menu(label).replace('&', "&&"), |ui, _| {
                for child in children {
                    entry_ui(ui, child, clicked);
                }
            });
        }
    }
}

pub fn menu_bar(app: &mut CadApp, ui: &mut egui::Ui) {
    use std::cell::Cell;
    let tree = tree(app);
    // Each title owns its body callback. Dispatch once after all the callbacks release
    // the menu tree, so a command can switch drawings and rebuild the recent list.
    let command = Cell::new(None);
    let provider = Cell::new(None);
    let titles = tree
        .iter()
        .map(|(menu, entries)| {
            let (command, provider, files) = (&command, &provider, &app.file_providers);
            MenuTitle::new(crate::i18n::menu(menu).to_owned(), move |ui| {
                if menu == "File" && files.enabled() {
                    Menu::submenu_row(ui, crate::tl!("Open Recent — file provider"), |ui, _| {
                        if let Some(resource) = files.recent_menu(ui) {
                            provider.set(Some(resource));
                        }
                    });
                }
                let mut clicked = None;
                for entry in entries {
                    entry_ui(ui, entry, &mut clicked);
                }
                if clicked.is_some() {
                    command.set(clicked);
                }
            })
        })
        .collect();
    let frame = egui::Frame::NONE.fill(crate::theme::Tokens::get().chrome_dark).inner_margin(egui::Margin::symmetric(6, 0));
    egui::Panel::top("cc_menubar").resizable(false).frame(frame).show(ui, |ui| {
        // The native and browser shells explicitly choose whether the in-window menu is visible.
        // F10 toggles polar tracking. The command recorder also owns Alt chords.
        MenuBar::new(crate::tl!("Main menu"), titles).keyboard(false).in_view(true).size(craft::theme::ControlSize::Sm).show(ui);
    });
    if let Some(resource) = provider.take() {
        let _ = app.run(PROVIDER_RECENT_OPEN, json!({"resource":resource}));
    } else if let Some(id) = command.take() {
        activate(app, &id);
    }
}

/// Activate a menu command. QuickCalc toggles and RESTOREINTERFACE runs transparently, and
/// Reference Manager closes its palette when it is open (typed XREF only opens it); other items
/// clear pending command-line text and start their command interactively.
pub fn activate(app: &mut CadApp, id: &str) {
    // Neither cancels a command waiting for input.
    if matches!(id, "ui.toggle.quickcalc" | "restoreinterface") {
        run_transparent(app, id);
        return;
    }
    if id == "xref" && app.ui.docking.layout().contains(&crate::docking::Panel::ExternalRefs) {
        if let Err(e) = crate::xrefs::close_palette(app) {
            app.set_status(e);
        }
        return;
    }
    // From the Start tab, Ctrl+Tab returns to the drawing that was current; from a drawing it moves to the neighbour.
    // With fewer than two drawings there is nothing to move to, and a command waiting for input is left alone.
    if matches!(id, "document.next" | "document.prev") {
        if app.ui.start_tab && !app.session.docs.is_empty() {
            app.ui.start_tab = false;
        } else if app.session.docs.len() > 1 {
            let _ = app.run(id, json!({}));
        }
        return;
    }
    if let Some(name) = crate::keys::lisp_name(id) {
        // What was typed goes only when a command starts.
        if app.start_lisp(name) {
            app.cmd.buffer.clear();
        }
        return;
    }
    app.cmd.buffer.clear();
    app.start(id);
}

/// Activate the menu command `id` from a native menu bar, which takes the Edit menu's key
/// equivalents (⌘C, ⌘X, ⌘V, ⌘A, ⌘Z, ⇧⌘Z) before any window sees them: while a text field has
/// the keyboard, in the main window or a floating panel's own window, the field gets the key
/// and the drawing command does not run. File > Close (⌘W) closes the front window as it does in
/// other Mac apps: an open dialog, and the drawing when there is none.
pub fn activate_native(app: &mut CadApp, ctx: &egui::Context, id: &str) {
    if id == "close" && app.ui.dialog.is_some() && !app.shows_modal() {
        // A question in front of the dialog waits for its answer.
        if !crate::docking::native_input_blocked(app, ctx) {
            app.close_dialog = crate::dialogs::Close::Asked;
        }
        return;
    }
    let (Some(window), Some(text)) = (text_field_window(ctx), text_command(id, ctx.os().is_mac())) else {
        activate(app, id);
        return;
    };
    match text {
        TextCommand::Paste => ctx.send_viewport_cmd_to(window, egui::ViewportCommand::RequestPaste),
        TextCommand::Events(events) if window == egui::ViewportId::ROOT => {
            app.synthetic.extend(events);
            ctx.request_repaint();
        }
        TextCommand::Events(events) => {
            // The menu took the key from the floating panel's own window: it reaches that window as the key pressed.
            let host = craft::ui::runtime::windows::WindowHost::of(ctx);
            let platform = craft::keymap::egui::platform(ctx);
            for equivalent in events.iter().filter_map(|event| key_equivalent(event, platform)) {
                host.key_equivalent(window, equivalent);
            }
        }
    }
}

/// The key equivalent the native menu took for `event`: a copy, a cut, or a key press as a tap of its chord.
fn key_equivalent(event: &egui::Event, platform: craft::keymap::Platform) -> Option<craft::ui::runtime::windows::KeyEquivalent> {
    use craft::ui::runtime::windows::KeyEquivalent;
    match event {
        egui::Event::Copy => Some(KeyEquivalent::Copy),
        egui::Event::Cut => Some(KeyEquivalent::Cut),
        egui::Event::Key { key, pressed: true, modifiers, .. } => {
            let key = craft::keymap::Key::from_egui(*key)?;
            Some(KeyEquivalent::Tap(craft::keymap::Chord::new(craft::keymap::Mods::from_egui(modifiers, platform), key)))
        }
        _ => None,
    }
}

/// The window whose text field has the keyboard: the window that has the keys (a floating panel's own OS window, or
/// the main window) while a text field there has the focus.
pub fn text_field_window(ctx: &egui::Context) -> Option<egui::ViewportId> {
    let host = craft::ui::runtime::windows::WindowHost::of(ctx);
    host.typing().then(|| host.key_window())
}

/// Whether a focused text field takes the menu command `id` ([`activate_native`]): a native
/// menu keeps such items enabled while one has the keyboard, whatever the drawing allows.
pub fn edits_text(id: &str) -> bool {
    text_command(id, false).is_some()
}

/// What a focused text field does for an Edit menu command.
#[derive(Debug, PartialEq)]
enum TextCommand {
    /// The clipboard text, which the window asks for and receives as `Paste`.
    Paste,
    Events(Vec<egui::Event>),
}

fn text_command(id: &str, mac: bool) -> Option<TextCommand> {
    let key = |key, shift| {
        let modifiers = egui::Modifiers { mac_cmd: mac, ctrl: !mac, command: true, shift, alt: false };
        TextCommand::Events([true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).into())
    };
    Some(match id {
        "copyclip" => TextCommand::Events(vec![egui::Event::Copy]),
        "cutclip" => TextCommand::Events(vec![egui::Event::Cut]),
        "pasteclip" => TextCommand::Paste,
        "u" => key(egui::Key::Z, false),
        "redo" => key(egui::Key::Z, true),
        "selectall" => key(egui::Key::A, false),
        _ => return None,
    })
}

/// Run `id` with default parameters without cancelling the active command, as the drafting
/// toggles (F3, F7-F12, the status bar buttons) are in AutoCAD.
pub fn run_transparent(app: &mut CadApp, id: &str) {
    match app.session.execute(id, &json!({})) {
        Ok(v) => {
            // One history entry per line: the history gives each entry one row.
            for line in v.get("message").and_then(Value::as_str).into_iter().flat_map(str::lines) {
                app.session.echo(line.to_string());
            }
        }
        Err(_) => {
            let _ = app.run(id, json!({}));
        }
    }
}

/// CADCraft's keyboard shortcuts and function keys, each with the command it runs. Every shortcut a
/// command shows (its registry `key`, or a UI command's) must be here, or pressing it does nothing.
pub(crate) fn builtin_shortcuts() -> Vec<(egui::KeyboardShortcut, &'static str)> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
    let cmd = Modifiers::COMMAND;
    let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    // Next and previous drawing: Ctrl+Tab, which on macOS is the Control key, as Cmd+Tab switches applications there.
    let next_drawing = if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND };
    vec![
        (sc(cmd_shift, Key::A), "pickstyle"),
        (sc(cmd_shift, Key::Z), "redo"),
        (sc(cmd, Key::Z), "u"),
        (sc(cmd, Key::Y), "redo"),
        (sc(cmd, Key::N), "new"),
        (sc(cmd, Key::W), "close"),
        (sc(cmd, Key::O), "ui.open"),
        (sc(cmd_shift, Key::S), "ui.saveas"),
        (sc(cmd, Key::S), "qsave"),
        (sc(cmd, Key::P), "plot"),
        (sc(cmd, Key::A), "selectall"),
        (sc(cmd, Key::F), "ui.dialog.find"),
        (sc(cmd, Key::K), "hyperlink"),
        (sc(cmd_shift, Key::C), "copybase"),
        (sc(cmd, Key::C), "copyclip"),
        (sc(cmd, Key::X), "cutclip"),
        (sc(Modifiers::COMMAND | Modifiers::ALT, Key::V), "pastespec"),
        (sc(cmd_shift, Key::V), "pasteblock"),
        (sc(cmd, Key::V), "pasteclip"),
        (sc(cmd, Key::Num1), "ui.panel.properties"),
        (sc(cmd, Key::Num3), "ui.toggle.toolsets"),
        (sc(cmd, Key::Num9), "ui.toggle.cmdline"),
        (sc(next_drawing | Modifiers::SHIFT, Key::Tab), "document.prev"),
        (sc(next_drawing, Key::Tab), "document.next"),
        (sc(Modifiers::NONE, Key::F1), "ui.dialog.commands"),
        (sc(Modifiers::NONE, Key::F2), "ui.toggle.history"),
        (sc(Modifiers::NONE, Key::F3), "osnap"),
        (sc(Modifiers::NONE, Key::F5), "isoplane"),
        (sc(cmd, Key::E), "isoplane"),
        (sc(Modifiers::NONE, Key::F7), "grid"),
        (sc(Modifiers::NONE, Key::F8), "ortho"),
        (sc(Modifiers::NONE, Key::F9), "snap"),
        (sc(Modifiers::NONE, Key::F10), "polar"),
        (sc(Modifiers::NONE, Key::F11), "otrack"),
        (sc(Modifiers::NONE, Key::F12), "dynmode"),
        (restore_shortcut(), "restoreinterface"),
    ]
}

/// RESTOREINTERFACE's key, which no other command can take ([`crate::keys::allowed`]).
pub(crate) fn restore_shortcut() -> egui::KeyboardShortcut {
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::F12)
}

/// Whether the restore key was pressed in `viewport`, taking its events so nothing else reads them.
/// Alt must be up: the chord with Alt is one a user can give a command. A held key's repeats are
/// taken and run nothing. While a shortcut is recorded every key is the recorder's.
pub(crate) fn take_restore_key(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
    if crate::keys::recording(ctx) {
        return false;
    }
    let restore = restore_shortcut().logical_key;
    ctx.input_mut_for(viewport, |input| {
        let mut pressed = false;
        input.events.retain(|e| {
            let egui::Event::Key { key, pressed: true, repeat, modifiers, .. } = e else { return true };
            let hit = *key == restore && modifiers.command && modifiers.shift && !modifiers.alt;
            pressed |= hit && !repeat;
            !hit
        });
        pressed
    })
}

/// Where an Alt tap stands between frames: `None` while Alt is up, `Some(true)` while it is down with
/// nothing else so far, `Some(false)` once it was not alone. Nothing else is kept: which keys and
/// buttons are down is worked out afresh each frame, so a release that never came cannot stick.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct AltTap(Option<bool>);

impl AltTap {
    fn interrupt(&mut self) {
        if let Some(alone) = &mut self.0 {
            *alone = false;
        }
    }
    /// Alt went down (`held`: a key or button was already down), or came up. Returns `true` when
    /// that completes a tap nothing else touched.
    fn step(&mut self, down: bool, held: bool) -> bool {
        match (self.0, down) {
            (None, true) => {
                // A button or key that was down before Alt (a drag in progress) makes Alt part of that.
                self.0 = Some(!held);
                false
            }
            (Some(alone), false) => {
                self.0 = None;
                alone
            }
            _ => false,
        }
    }
}

/// Whether `item` was down when the frame began, from whether it is down at its end and the first
/// event about it in the frame (`Some(true)`: a press, `Some(false)`: a release): a press that is not a
/// key repeat found it up, a release found it down.
fn down_at_frame_start(down_now: bool, first: Option<(bool, bool)>) -> bool {
    match first {
        Some((pressed, repeat)) => !pressed || repeat,
        None => down_now,
    }
}

fn set_member<T: PartialEq>(set: &mut Vec<T>, item: T, down: bool) {
    set.retain(|x| *x != item);
    if down {
        set.push(item);
    }
}

/// Pressing and releasing Alt on its own shows a hidden in-window menu bar, as in other Windows and
/// Linux programs: once the bar is hidden, nothing in the window says how to bring it back (#3836).
/// Alt with a key, a click, the wheel or typed text is a shortcut, not this, and so is Alt-Tab (the
/// window loses focus before Alt comes up), Alt with Shift, Ctrl or Win (a keyboard-layout switch),
/// and Alt tapped while a mouse button or another key is already held. Where the host has a native
/// menu bar (macOS), Option on its own does nothing.
///
/// The frame's events are read in order, so Alt going down and up within one frame counts. A real
/// Alt arrives as a change of the modifiers and as a key event of its own (`AltLeft`, `AltRight`),
/// in either order; both are taken for the same press, and the Alt keys themselves are not "another
/// key". With both Alt keys down, letting go of one is not letting go of Alt.
pub(crate) fn alt_shows_menu_bar(app: &mut CadApp, ctx: &egui::Context) {
    use egui::{Event, Key, PointerButton};
    fn is_alt(key: &Key) -> bool {
        matches!(key, Key::AltLeft | Key::AltRight)
    }
    let mut tap = app.alt_tap;
    let mut show = false;
    let mut focus_changed = false;
    ctx.input(|i| {
        // What was down at the start of the frame: egui's end-of-frame state with this frame's
        // events undone. Rebuilt every frame, so nothing stays down in it for longer than egui's own
        // state says.
        let first_key = |key: Key| {
            i.events.iter().find_map(|e| match e {
                Event::Key { key: k, pressed, repeat, .. } if *k == key => Some((*pressed, *repeat)),
                _ => None,
            })
        };
        let mut keys: Vec<Key> = Vec::new();
        let mut alts: Vec<Key> = Vec::new();
        for k in i.keys_down.iter().copied().chain(i.events.iter().filter_map(|e| match e {
            Event::Key { key, .. } => Some(*key),
            _ => None,
        })) {
            if down_at_frame_start(i.keys_down.contains(&k), first_key(k)) {
                set_member(if is_alt(&k) { &mut alts } else { &mut keys }, k, true);
            }
        }
        let mut buttons: Vec<PointerButton> = Vec::new();
        for b in [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle, PointerButton::Extra1, PointerButton::Extra2] {
            let first = i.events.iter().find_map(|e| match e {
                Event::PointerButton { button, pressed, .. } if *button == b => Some((*pressed, false)),
                _ => None,
            });
            if down_at_frame_start(i.pointer.button_down(b), first) {
                buttons.push(b);
            }
        }
        for e in &i.events {
            match e {
                Event::Key { key, pressed, .. } if is_alt(key) => {
                    set_member(&mut alts, *key, *pressed);
                    // The last Alt key coming up ends it; the modifiers change says the same.
                    if alts.is_empty() || *pressed {
                        show |= tap.step(*pressed, !keys.is_empty() || !buttons.is_empty());
                    }
                }
                Event::ModifiersChanged(m) => {
                    // Shift, Ctrl and Win: this change is what says they are down together with Alt.
                    if m.shift || m.ctrl || m.command || m.mac_cmd {
                        tap.interrupt();
                    }
                    if !m.alt {
                        alts.clear();
                    }
                    show |= tap.step(m.alt, !keys.is_empty() || !buttons.is_empty());
                    if m.alt && (m.shift || m.ctrl || m.command || m.mac_cmd) {
                        tap.interrupt();
                    }
                }
                // A key's release counts too: a key forwarded from a floating panel's window
                // arrives with its own Alt, apart from the press.
                Event::Key { key, pressed, .. } => {
                    set_member(&mut keys, *key, *pressed);
                    tap.interrupt();
                }
                Event::PointerButton { button, pressed, .. } => {
                    set_member(&mut buttons, *button, *pressed);
                    tap.interrupt();
                }
                Event::MouseWheel { .. } | Event::Text(_) => tap.interrupt(),
                // A window that loses focus (Alt-Tab) first reports Alt as released, then the focus
                // change, in the same frame: the release alone must not count as a tap. Nothing is
                // down once the window is not in focus.
                Event::WindowFocused(_) => {
                    focus_changed = true;
                    tap.interrupt();
                    keys.clear();
                    buttons.clear();
                    alts.clear();
                }
                _ => {}
            }
        }
        let m = i.modifiers;
        if m.shift || m.ctrl || m.command || m.mac_cmd {
            tap.interrupt();
        }
    });
    app.alt_tap = tap;
    if show && !focus_changed && !app.native_menus {
        app.ui.in_window_menu = true;
    }
}

/// Keyboard shortcuts and function keys: the user's ([`crate::keys`]) and CADCraft's own.
pub fn shortcuts(app: &mut CadApp, ctx: &egui::Context) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    // A recording ends with the dialog it was started in; while it lasts the keys are its own, and so
    // is the key that ended it until it is released or the user moves on, even once the dialog has closed.
    // A Copy, Cut or Paste a floating panel's window ran ends that wait, as the same chord here does;
    // a recording in progress (no key pressed yet) drops it.
    let float_edits = std::mem::take(&mut app.fired_edits);
    crate::keys::settle_recording(ctx, !float_edits.is_empty());
    if app.ui.dialog.as_deref() != Some(crate::keys::DIALOG) {
        crate::keys::stop_recording(ctx);
    }
    if crate::keys::recording(ctx) {
        return;
    }
    let pairs = crate::keys::effective_cached(ctx, &app.ui.shortcuts);
    crate::clipboard::mirror(app, ctx);
    // Restoring the interface works from anywhere: with a text field focused, on the Start page and
    // with every bar hidden.
    if take_restore_key(ctx, ctx.viewport_id()) {
        run_transparent(app, "restoreinterface");
    }
    if app.closing.is_some() {
        return;
    }
    crate::clipboard::pump(app, ctx);
    // A palette toggle is global even while its expression field owns keyboard focus.
    let quickcalc = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num8);
    if pairs.iter().any(|(s, id)| *s == quickcalc && id == "ui.toggle.quickcalc") && ctx.input_mut(|i| i.consume_shortcut(&quickcalc)) {
        run_transparent(app, "ui.toggle.quickcalc");
    }
    if crate::framework::widget_has_keyboard(ctx) {
        return;
    }
    // Cmd/Ctrl+C, X and V arrive as clipboard events, not key presses.
    // Why: keep clipboard commands and PasteTable in one ordered queue so same-frame events
    // (such as Copy followed by Paste) dispatch in arrival order instead of PasteTable running
    // ahead of earlier commands.
    enum QueuedShortcut {
        Command { id: String, from_clipboard: bool, recovered_serial: Option<u64> },
        PasteTable(String),
        PasteImage(Vec<u8>),
    }

    /// Whether the command `id` is already in this frame's queue. A recovered paste only stands for
    /// its own copy: it does not stop a later paste of the same command, which a complete clipboard
    /// from another window brought in the same frame, from running when the recovery is refused.
    fn queued(queue: &[QueuedShortcut], seen: &[String], id: &str, recovered: Option<u64>) -> bool {
        seen.iter().any(|s| s == id)
            || recovered.is_some_and(|serial| {
                queue.iter().any(|q| matches!(q, QueuedShortcut::Command { id: i, recovered_serial: Some(s), .. } if i == id && *s == serial))
            })
    }

    let mut queue: Vec<QueuedShortcut> = Vec::new();
    let mut seen_cmds: Vec<String> = Vec::new();
    let mut pasted_table = false;
    // A Paste event in this frame may stay for the command line (or be rejected): do not run its
    // keyboard chord too. Read it before `shortcut_actions` takes the frame's events.
    let command_line_paste =
        float_edits.iter().any(|e| matches!(e, egui::Event::Paste(_))) || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
    for action in crate::clipboard::shortcut_actions(app, ctx, float_edits) {
        let recovered_serial = match &action {
            crate::clipboard::ShortcutAction::RecoveredPaste { serial, .. } => Some(*serial),
            _ => None,
        };
        match action {
            crate::clipboard::ShortcutAction::Command(id) | crate::clipboard::ShortcutAction::RecoveredPaste { id, .. } => {
                let id = id.to_string();
                if !queued(&queue, &seen_cmds, &id, recovered_serial) {
                    if recovered_serial.is_none() {
                        seen_cmds.push(id.clone());
                    }
                    queue.push(QueuedShortcut::Command { id, from_clipboard: true, recovered_serial });
                }
            }
            crate::clipboard::ShortcutAction::PasteTable(tsv) => {
                pasted_table = true;
                queue.push(QueuedShortcut::PasteTable(tsv));
            }
            crate::clipboard::ShortcutAction::PasteImage(png) => queue.push(QueuedShortcut::PasteImage(png)),
        }
    }
    ctx.input_mut(|i| {
        for (s, id) in &pairs {
            // The restore chord was taken above with its exact modifiers. egui would also match it
            // here with Alt held, which is a chord that stays free.
            if id == "restoreinterface" && *s == restore_shortcut() {
                continue;
            }
            if i.consume_shortcut(s)
                && !(pasted_table && matches!(id.as_str(), "pasteclip" | "pasteblock"))
                && !(command_line_paste && crate::clipboard::paste_id(id).is_some())
                && !seen_cmds.contains(id)
            {
                seen_cmds.push(id.clone());
                queue.push(QueuedShortcut::Command { id: id.clone(), from_clipboard: false, recovered_serial: None });
            }
        }
    });
    for item in queue {
        let (id, from_clipboard, recovered_serial) = match item {
            QueuedShortcut::PasteTable(tsv) => {
                app.cmd.buffer.clear();
                if let Err(e) = app.session.start_paste_table(&tsv, None) {
                    app.session.echo(e.to_string());
                }
                continue;
            }
            QueuedShortcut::PasteImage(png) => {
                app.cmd.buffer.clear();
                if let Err(e) = app.session.start_paste_image(&png) {
                    app.session.echo(e.to_string());
                }
                continue;
            }
            QueuedShortcut::Command { id, from_clipboard, recovered_serial } => (id, from_clipboard, recovered_serial),
        };
        let id = id.as_str();
        // A paste command bound to another key has read nothing yet: it is held like a menu paste.
        if let Some(id) = crate::clipboard::paste_id(id).filter(|_| from_clipboard) {
            crate::clipboard::run_read(app, id, recovered_serial);
            continue;
        }
        // ISOPLANE (F5, Ctrl+E) switches the plane without cancelling the active command.
        if id == "isoplane" {
            if let Some(m) = app.session.execute(id, &json!({})).ok().and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string)) {
                app.session.echo(m);
            }
            continue;
        }
        // Toggles run transparently (they don't cancel the active command).
        let transparent = ["osnap", "grid", "ortho", "snap", "polar", "otrack", "dynmode", "pickstyle"].contains(&id);
        if transparent || id.starts_with("ui.") {
            run_transparent(app, id);
        } else {
            activate(app, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use cadcraft_engine::Session;
    use cadcraft_engine::cmd::file::{IoHooks, io, set_io};
    use serde_json::{Value, json};

    use crate::{CadApp, Services};

    fn fake_plot(_: &cadcraft_doc::Drawing, _: &cadcraft_doc::Space, _: &Value) -> Result<Vec<u8>, String> {
        Ok(b"%PDF-1.4 test".to_vec())
    }

    /// An app whose save dialog records the suggested name and answers `answer`.
    fn app_with_picker(answer: Option<String>) -> (CadApp, Rc<RefCell<Vec<String>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&asked);
        let services = Services {
            pick_open: None,
            pick_save: Some(Box::new(move |name: &str| {
                log.borrow_mut().push(name.to_string());
                answer.clone()
            })),
            ..Services::default()
        };
        (CadApp::new(Session::new(), services), asked)
    }

    /// A registry shortcut ("Cmd+Shift+Z", "F8") as egui reads it.
    fn parse_shortcut(s: &str) -> Option<egui::KeyboardShortcut> {
        let mut m = egui::Modifiers::NONE;
        let (mods, key) = s.rsplit_once('+').unwrap_or(("", s));
        for part in mods.split('+').filter(|p| !p.is_empty()) {
            match part {
                "Cmd" => m |= egui::Modifiers::COMMAND,
                "Ctrl" => m |= egui::Modifiers::CTRL,
                "Shift" => m |= egui::Modifiers::SHIFT,
                "Alt" => m |= egui::Modifiers::ALT,
                _ => return None,
            }
        }
        Some(egui::KeyboardShortcut::new(m, egui::Key::from_name(key)?))
    }

    /// A floating panel's own window has its own input: the key is taken from it there.
    #[test]
    fn the_restore_key_is_taken_from_the_window_it_was_pressed_in() {
        let ctx = egui::Context::default();
        let float = egui::ViewportId::from_hash_of("float");
        let chord = |modifiers, repeat| egui::Event::Key { key: egui::Key::F12, physical_key: None, pressed: true, repeat, modifiers };
        let plain = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        ctx.input_mut_for(float, |i| i.events.push(chord(plain, false)));
        assert!(!super::take_restore_key(&ctx, egui::ViewportId::ROOT));
        assert!(super::take_restore_key(&ctx, float));
        assert!(ctx.input_for(float, |i| i.events.is_empty()));
        ctx.input_mut_for(float, |i| i.events.push(chord(plain, true)));
        assert!(!super::take_restore_key(&ctx, float), "a held key restores once");
        ctx.input_mut_for(float, |i| i.events.push(chord(plain | egui::Modifiers::ALT, false)));
        assert!(!super::take_restore_key(&ctx, float), "with Alt it is another key");
    }

    #[test]
    fn every_shown_shortcut_runs_its_command() {
        // Handled outside the table: Delete by the command line (it erases the selection only when
        // the line is empty), Cmd+8 before it (QuickCalc's own field keeps focus), Cmd+Q by the
        // macOS app menu, the only place that shows it.
        let elsewhere = [("Delete", "erase.selection"), ("Cmd+8", "ui.toggle.quickcalc"), ("Cmd+Q", "ui.quit")];
        let table = super::builtin_shortcuts();
        let shown = cadcraft_engine::command_specs()
            .iter()
            .filter_map(|c| Some((c.shortcut?, c.id)))
            .chain(super::UI_COMMANDS.iter().filter_map(|(id, _, _, sc)| Some(((*sc)?, *id))));
        let mut missing = Vec::new();
        for (key, id) in shown {
            if elsewhere.contains(&(key, id)) {
                continue;
            }
            let sc = parse_shortcut(key).unwrap_or_else(|| panic!("{id}: unreadable shortcut {key}"));
            // The table may run a command's UI form (`ui.open` for `open`), which does the same.
            if !table.iter().any(|(s, i)| *s == sc && (*i == id || i.strip_prefix("ui.") == Some(id))) {
                missing.push(format!("{key} {id}"));
            }
        }
        assert!(missing.is_empty(), "shown but not run: {missing:?}");
    }

    #[test]
    fn plot_print_and_exportpdf_open_the_plot_dialog() {
        set_io(IoHooks { read: |_, _| Err("no reader in tests".into()), write: |_, _| Err("no writer in tests".into()), plot: Some(fake_plot) });
        if io().and_then(|h| h.plot).is_none() {
            return; // another test installed hooks without a plotter first
        }
        let (mut app, asked) = app_with_picker(None);

        // Toolbar, menu, Cmd+P and typed PRINT open the Plot dialog; its OK asks for the file.
        app.start("plot");
        assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
        app.ui.dialog = None;
        app.cmdline("print");
        assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
        // EXPORTPDF opens it for a PDF file (`tests/export_pdf_dialog.rs`).
        app.start("exportpdf");
        assert_eq!(app.ui.dialog.as_deref(), Some("exportpdf"));

        // Programmatic calls never open a dialog.
        app.ui.dialog = None;
        for cmd in ["plot", "exportpdf"] {
            let r = app.run(cmd, json!({})).unwrap();
            assert!(r["data"].is_string());
            assert!(app.ui.dialog.is_none());
        }
        assert!(asked.borrow().is_empty());
    }
}

#[cfg(test)]
mod reference_order_tests {
    use cadcraft_engine::Session;

    use super::{Entry, Reference, reference, tree};
    use crate::{CadApp, Services};

    fn label(e: &Entry) -> &str {
        match e {
            Entry::Item { label, .. } | Entry::Sub { label, .. } => label,
        }
    }

    /// Every item the reference lists comes in the reference's order, at every level, and the
    /// items the reference lacks follow them.
    fn check(path: &str, entries: &[Entry], reference: &[Reference], failures: &mut Vec<String>) {
        let theirs = |e: &Entry| reference.iter().find(|r| super::same_item(label(e), r.label)).map(|r| r.label);
        let known = |e: &Entry| theirs(e).is_some();
        // Our items by the reference's names for them, to compare orders.
        let listed: Vec<&str> = entries.iter().filter_map(theirs).collect();
        let expected: Vec<&str> = reference.iter().map(|r| r.label).filter(|l| listed.contains(l)).collect();
        if listed != expected {
            failures.push(format!("{path}: {listed:?} should be {expected:?}"));
        }
        if let (Some(unlisted), Some(last)) = (entries.iter().position(|e| !known(e)), entries.iter().rposition(known))
            && unlisted < last
        {
            failures.push(format!("{path}: {} comes before the reference's items", entries.get(unlisted).map_or("?", label)));
        }
        for e in entries {
            if let Entry::Sub { label, children } = e
                && let Some(r) = reference.iter().find(|r| r.label == *label)
            {
                check(&format!("{path} > {label}"), children, &r.children, failures);
            }
        }
    }

    #[test]
    fn menus_follow_the_reference_tree() {
        let app = CadApp::new(Session::new(), Services::default());
        let mut failures = Vec::new();
        for (menu, entries) in tree(&app) {
            let r = reference().iter().find(|r| r.label == menu).unwrap_or_else(|| panic!("{menu} is not in the reference tree"));
            check(&menu, &entries, &r.children, &mut failures);
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn reference_tree_is_nested_by_indentation() {
        assert_eq!(reference().iter().map(|r| r.label).collect::<Vec<_>>(), super::MENUS);
        let draw = reference().iter().find(|r| r.label == "Draw").unwrap();
        let circle = draw.children.iter().find(|r| r.label == "Circle").unwrap();
        assert_eq!(circle.children.first().map(|r| r.label), Some("Center, Radius"));
    }

    #[test]
    fn open_recent_stays_after_open() {
        let app = CadApp::new(Session::new(), Services::default());
        let file = tree(&app).into_iter().find(|(m, _)| m == "File").map(|(_, e)| e).unwrap_or_default();
        let open = file.iter().position(|e| matches!(e, Entry::Item { id, .. } if id == "open")).unwrap();
        assert_eq!(file.get(open + 1).map(label), Some(super::OPEN_RECENT));
    }

    /// File ▸ Exit (#4352) closes the window the way its close button does: it asks for a close
    /// (`quit_requested`) without confirming it, so unsaved drawings are still asked about
    /// (`request_quit`). macOS and the web have no such item: macOS quits from its app menu.
    #[test]
    fn file_menu_ends_with_exit_which_closes_like_the_window_button() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let file = tree(&app).into_iter().find(|(m, _)| m == "File").map(|(_, e)| e).unwrap_or_default();
        let exit = file.iter().find_map(|e| match e {
            Entry::Item { label, id, .. } if id == "ui.quit" => Some(label.as_str()),
            _ => None,
        });
        if cfg!(any(target_os = "macos", target_arch = "wasm32")) {
            assert_eq!(exit, None);
            return;
        }
        assert_eq!(exit, Some("Exit"));
        assert_eq!(file.last().map(label), Some("Exit"), "Exit is the last item of File");
        app.run("ui.quit", serde_json::json!({})).unwrap();
        assert!(app.quit_requested && !app.quit_confirmed, "a close request, not a confirmed quit");
    }

    /// Edit starts with Undo and Redo, as the reference's does: its Undo is named by the last
    /// command, so a plain label match sent Undo to the end of the menu (#2658 review).
    #[test]
    fn edit_starts_with_undo_and_redo() {
        let app = CadApp::new(Session::new(), Services::default());
        let edit = tree(&app).into_iter().find(|(m, _)| m == "Edit").map(|(_, e)| e).unwrap_or_default();
        assert_eq!(edit.iter().take(2).map(label).collect::<Vec<_>>(), ["Undo", "Redo"]);
    }
}

#[cfg(test)]
mod shortcut_label_tests {
    use super::shortcut_label;

    #[test]
    fn shortcut_label_per_platform() {
        assert_eq!(shortcut_label("Cmd+Shift+Z", true), "⇧⌘Z");
        assert_eq!(shortcut_label("Cmd+Z", true), "⌘Z");
        assert_eq!(shortcut_label("Cmd+Shift+Z", false), "Ctrl+Shift+Z");
        assert_eq!(shortcut_label("Cmd+Z", false), "Ctrl+Z");
        assert_eq!(shortcut_label("Shift+F3", false), "Shift+F3");
        assert_eq!(shortcut_label("Shift+F3", true), "⇧F3");
        assert_eq!(shortcut_label("F1", false), "F1");
        assert_eq!(shortcut_label("F1", true), "F1");
    }
}

#[cfg(test)]
mod units_dialog_tests {
    use cadcraft_engine::Session;
    use serde_json::json;

    use crate::{CadApp, Services};

    #[test]
    fn units_typed_opens_dialog_json_runs_command() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.cmdline("UNITS");
        assert_eq!(app.ui.dialog.as_deref(), Some("units"));
        app.ui.dialog = None;
        app.start("un");
        assert_eq!(app.ui.dialog.as_deref(), Some("units"));
        app.ui.dialog = None;
        let r = app.run("units", json!({ "lunits": 4, "luprec": 3, "insunits": 4 })).unwrap();
        assert_eq!(r["lunits"], 4);
        assert!(app.ui.dialog.is_none(), "JSON calls never open dialogs");
        let h = &app.session.doc().unwrap().header;
        assert_eq!((h.i64("LUNITS", 0), h.i64("LUPREC", 0), h.i64("INSUNITS", 0)), (4, 3, 4));
    }
}

#[cfg(test)]
mod clipboard_order_tests {
    use cadcraft_engine::Session;
    use serde_json::json;

    use crate::{CadApp, Services};

    fn app_with_selected_line() -> CadApp {
        let mut app = CadApp::new(Session::new(), Services::default());
        let r = app.session.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let h = cadcraft_doc::Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
        app.session.set_selection(vec![h]);
        app
    }

    fn dispatch_events(app: &mut CadApp, events: Vec<egui::Event>) {
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput { events, ..Default::default() });
        super::shortcuts(app, &ctx);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
    }

    #[test]
    fn copy_before_paste_table_in_same_frame_keeps_pastetable_active() {
        let mut app = app_with_selected_line();
        dispatch_events(&mut app, vec![egui::Event::Copy, egui::Event::Paste("A\tB\n1\t2".into())]);
        assert!(!app.session.clipboard.is_empty());
        assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pastetable"));
    }

    #[test]
    fn paste_table_before_copy_runs_copy_after_pastetable() {
        let mut app = app_with_selected_line();
        dispatch_events(&mut app, vec![egui::Event::Paste("A\tB\n1\t2".into()), egui::Event::Copy]);
        assert!(!app.session.clipboard.is_empty());
        assert!(app.session.running.is_none());
    }

    #[test]
    fn paste_table_suppresses_duplicate_paste_shortcut_and_deduplicates_copy() {
        let mut app = app_with_selected_line();
        dispatch_events(
            &mut app,
            vec![
                egui::Event::Copy,
                egui::Event::Paste("A\tB\n1\t2".into()),
                // If Copy deduplication failed, this trailing Copy would cancel `pastetable`.
                egui::Event::Copy,
                egui::Event::Key { key: egui::Key::V, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND },
            ],
        );
        assert!(!app.session.clipboard.is_empty());
        assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pastetable"));
    }
}
