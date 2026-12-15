//! # Adding a group to Properties
//!
//! An application that builds against `cadcraft-ui-egui` can register a collapsible group
//! on its own `CadApp`. Register once during app setup. The palette calls `applies` for
//! each nonempty selection and shows matching groups in registration order above General.
//! With no registrations the built-in palette is unchanged.
//!
//! ## Example for an electrical drawing
//!
//! Suppose the drawing uses the layers `E-LIGHTING` and `E-POWER`. This example interprets a
//! single line on the lighting layer as a lighting circuit. Moving it to the power layer
//! makes the group disappear. Undo and reselect the line to see it again. These layer
//! names are a convention of this example. CADCraft imposes no naming or industry rules.
//!
//! ```rust
//! use cadcraft_engine::{Session, doc::{EntityKind, Handle}};
//! use cadcraft_ui_egui::{CadApp, property_groups::{PropertyGroup, PropertyItem}};
//! use serde_json::json;
//!
//! struct Electrical;
//!
//! impl PropertyGroup for Electrical {
//!     fn applies(&self, session: &Session, selection: &[Handle]) -> bool {
//!         let [handle] = selection else { return false };
//!         session.doc().ok().and_then(|d| d.entity(*handle)).is_some_and(|e| {
//!             matches!(e.kind, EntityKind::Line(_)) && e.common.layer == "E-LIGHTING"
//!         })
//!     }
//!
//!     fn items(&self, _: &Session, selection: &[Handle]) -> Vec<PropertyItem> {
//!         vec![
//!             PropertyItem::Field { label: "Circuit type", value: "Lighting".into() },
//!             PropertyItem::Action {
//!                 label: "Move to power layer",
//!                 command: "properties.set",
//!                 params: json!({"handles": [selection[0].hex()], "layer": "E-POWER"}),
//!             },
//!         ]
//!     }
//! }
//!
//! let mut app = CadApp::new(Session::new(), Default::default());
//! assert!(app.register_property_group("example.electrical", "Electrical", Electrical));
//! ```
//!
//! ## Adapting the example
//!
//! - Use a stable ID unique within the app. CADCraft keys collapse state by ID,
//!   translates titles and labels, and displays values verbatim.
//! - Match the complete selection in `applies`. Return false for unsupported combinations.
//!   The check runs during painting, including when the group is collapsed.
//! - Recheck the active drawing and target before using cached data. Avoid drawing
//!   changes or expensive work during painting.
//! - Use `Field` for read-only data. An `Action` runs only when the user activates its button.
//!   CADCraft runs it through `CadApp::run` and reports errors in the status area.
//!   Changing the drawing, revision, selection or command target drops button focus.
//!   The command owns validation and Undo. If the selection changes, remaining groups
//!   are evaluated on the next frame.
//! - This API is for trusted applications built with CADCraft. It does not load external
//!   modules or add commands, drawing data, or a new view to the All / My control.
//!   Providers run on the UI thread. A plug-in adapter should read cached descriptions
//!   here and keep external code off the UI thread.

use crate::CadApp;
use cadcraft_doc::Handle;
use cadcraft_engine::Session;
use serde_json::Value;

/// Content presented by CADCraft. Labels are English translation keys.
pub enum PropertyItem {
    /// A read-only value formatted by the provider, including any units.
    Field { label: &'static str, value: String },
    /// A button invoking an existing command with the given arguments.
    Action { label: &'static str, command: &'static str, params: Value },
}

/// A trusted, application-side provider for a single inspector section.
pub trait PropertyGroup: Send {
    /// Called each frame for a nonempty selection. Check the entire selection,
    /// including mixed types. Avoid expensive lookups and side effects here.
    fn applies(&self, session: &Session, selection: &[Handle]) -> bool;

    /// Describe the body without mutating the session. The palette requests
    /// items only while the body is visible, including collapse animations.
    fn items(&self, session: &Session, selection: &[Handle]) -> Vec<PropertyItem>;
}

pub(crate) struct Registration {
    id: &'static str,
    title: &'static str,
    provider: Box<dyn PropertyGroup>,
}

impl CadApp {
    /// Add a group above the standard properties, in registration order.
    /// Use a stable, namespaced ID independent of the English title.
    /// Returns false for a blank ID or title, or an ID already used in this app.
    pub fn register_property_group(&mut self, id: &'static str, title: &'static str, provider: impl PropertyGroup + 'static) -> bool {
        if id.trim().is_empty() || title.trim().is_empty() || self.property_groups.iter().any(|g| g.id == id) {
            return false;
        }
        self.property_groups.push(Registration { id, title, provider: Box::new(provider) });
        true
    }

    /// Return the selection for the built-in rows, refreshing it only after a command.
    pub(crate) fn show_property_groups(&mut self, ui: &mut egui::Ui) -> Vec<Handle> {
        let selection = self.session.selection();
        let Some((command, params)) = self.group_action(ui, &selection) else { return selection };
        if let Err(error) = self.run(command, params) {
            self.set_status(error);
        }
        ui.ctx().request_repaint();
        self.session.selection()
    }

    fn group_action(&self, ui: &mut egui::Ui, selection: &[Handle]) -> Option<(&'static str, Value)> {
        if selection.is_empty() {
            return None;
        }
        for group in &self.property_groups {
            if !group.provider.applies(&self.session, selection) {
                continue;
            }
            let response =
                egui::CollapsingHeader::new(crate::i18n::t(group.title)).id_salt(("property-group", group.id)).default_open(true).show(ui, |ui| {
                    for item in group.provider.items(&self.session, selection) {
                        match item {
                            PropertyItem::Field { label, value } => crate::palettes::prop_row(ui, label, |ui| {
                                ui.add(egui::Label::new(value).wrap());
                            }),
                            PropertyItem::Action { label, command, params } => {
                                // A button in the same row can now target a different object.
                                // Keep the header state, but never transfer focus or a press to a new action.
                                let drawing = self.session.state().ok().map(|st| (st.uid, st.revision));
                                let target = (group.id, drawing, selection, label, command, &params);
                                let button = ui.push_id(target, |ui| ui.button(crate::i18n::t(label))).inner;
                                if button.clicked() {
                                    return Some((command, params));
                                }
                            }
                        }
                    }
                    None
                });
            if let Some(command) = response.body_returned.flatten() {
                return Some(command);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
