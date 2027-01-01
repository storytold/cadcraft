//! macOS: present CADCraft's command tree through the shared Craft native menu backend.

use cadcraft_ui_egui::menus::{self, Entry};
use cadcraft_ui_egui::{CadApp, i18n};
use craft_menu::{Chord, CommandRef, Gate, Item, ItemRole, Layout, LayoutOptions, Menu, MenuBar, MenuRole, Node};

pub struct NativeMenu {
    driver: Option<craft_menu::NativeMenu>,
}

/// Paste stays in winit: only its clipboard event carries the text/DXF payload.
/// Explicit drawing menu actions still use the internal clipboard.
fn accel(sc: &str) -> Option<Chord> {
    if matches!(sc, "Cmd+V" | "Cmd+Shift+V") || !(sc.contains("Cmd") || sc.contains("Ctrl")) {
        return None;
    }
    Chord::parse(sc).ok()
}

fn role(title: &str) -> MenuRole {
    match title {
        "File" => MenuRole::File,
        "Edit" => MenuRole::Edit,
        "View" => MenuRole::View,
        "Window" => MenuRole::Window,
        "Help" => MenuRole::Help,
        _ => MenuRole::Other,
    }
}

fn rows(entries: &[Entry], app: &CadApp, typing: bool) -> Vec<Node> {
    let language = app.language();
    entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Sub { label, children } => Some(Node::submenu(i18n::tr_menu(language, label), rows(children, app, typing))),
            Entry::Item { label, id, shortcut, enabled } => {
                // About and Settings belong in the native App menu, once each.
                if matches!(id.as_str(), "ui.dialog.about" | "options") {
                    return None;
                }
                let enabled = *enabled || (typing && menus::edits_text(id)) || (id == "close" && app.ui.dialog.is_some());
                let mut item = Item::new(CommandRef::new(id), i18n::tr(language, label)).enabled(enabled);
                if let Some(chord) = shortcut.as_deref().and_then(accel) {
                    item = item.shortcut(chord);
                    // Keep the existing native-action path, including text field focus and explicit
                    // drawing clipboard commands. The layout does not invent CAD bindings.
                    item.layout_shortcut = true;
                }
                Some(item.into())
            }
        })
        .collect()
}

fn layout(app: &CadApp, typing: bool) -> Layout {
    let language = app.language();
    let label = |english: &'static str| i18n::tr(language, english).to_owned();
    let mut menus = vec![
        Menu::new(
            "CADCraft",
            vec![
                Item::new(CommandRef::new("ui.dialog.about"), label("About CADCraft")).role(ItemRole::About).into(),
                Item::new(CommandRef::new("ui.discord"), label("Join the ArtCraft Discord…")).into(),
                Item::new(CommandRef::new("options"), label("Settings...")).role(ItemRole::Settings).into(),
            ],
        )
        .role(MenuRole::App),
    ];
    for (title, entries) in menus::tree(app) {
        menus.push(Menu::new(i18n::tr_menu(language, &title), rows(&entries, app, typing)).role(role(&title)));
    }
    // The shared built-in Quit asks the window to close, rather than terminating the process;
    // CADCraft's normal close guard continues to prompt for unsaved drawings (#2157).
    craft_menu::mac_layout(&MenuBar::new(menus), &LayoutOptions::new("CADCraft").label(&label))
}

impl NativeMenu {
    pub fn install(app: &mut CadApp, ctx: &egui::Context) -> Self {
        let driver = craft_menu::mac::install(ctx, &layout(app, false).bar);
        if driver.is_none() {
            log::warn!("could not install CADCraft's native menu");
            app.set_native_menus(false);
        }
        Self { driver }
    }

    pub fn poll(&mut self, app: &mut CadApp, ctx: &egui::Context) {
        let Some(driver) = &mut self.driver else { return };
        let typing = menus::text_field_window(ctx).is_some();
        driver.set_gate(Gate::default().modal(app.shows_modal()).recording_shortcut(cadcraft_ui_egui::keys::recording(ctx)).text_editing(typing));
        driver.poll(ctx);
        for command in driver.take_clicks(ctx) {
            // A preceding queued command can have opened a modal during this poll.
            if app.shows_modal() {
                continue;
            }
            if command.id == "ui.discord" {
                ctx.open_url(egui::OpenUrl::new_tab("https://discord.gg/artcraft"));
            } else {
                menus::activate_native(app, ctx, &command.id);
            }
            ctx.request_repaint();
        }
        let typing = menus::text_field_window(ctx).is_some();
        driver.set_gate(Gate::default().modal(app.shows_modal()).recording_shortcut(cadcraft_ui_egui::keys::recording(ctx)).text_editing(typing));
        let layout = layout(app, typing);
        let key = layout.bar.clone();
        for clash in driver.sync_with(&key, || layout) {
            log::warn!("CADCraft native menu: {clash:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::accel;

    #[test]
    fn native_menu_does_not_intercept_clipboard_paste_shortcuts() {
        assert!(accel("Cmd+V").is_none());
        assert!(accel("Cmd+Shift+V").is_none());
        assert!(accel("Cmd+Shift+S").is_some());
        assert!(accel("F3").is_none());
    }
}
