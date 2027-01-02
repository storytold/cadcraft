//! Host-independent 3D mouse preferences and navigation. Device I/O lives in the desktop app.
//! [`bindings`] holds the button-to-command table and `buttons_ui` its section of the dialog.

pub mod bindings;
mod buttons_ui;

use cadcraft_engine::View;
use cadcraft_geom::Vec2;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::Dialog;
use craft::ui::display::Text;
use craft::ui::form::SliderField;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::CadApp;
use bindings::Buttons;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub enabled: bool,
    /// Visible extents per second at full deflection.
    pub pan_speed: f64,
    /// Exponential zoom rate per second at full deflection.
    pub zoom_speed: f64,
    pub reverse_zoom: bool,
    /// Flip the left/right (`x`) or up/down (`y`) direction of panning.
    pub invert_pan_x: bool,
    pub invert_pan_y: bool,
    /// What each device button runs, by button number (from 1). An update replaces the whole
    /// table; a button that is not listed does nothing. See [`bindings`].
    #[serde(deserialize_with = "bindings::deserialize_buttons")]
    pub buttons: Buttons,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            pan_speed: 0.8,
            zoom_speed: 1.6,
            reverse_zoom: false,
            invert_pan_x: false,
            invert_pan_y: false,
            buttons: bindings::default_buttons(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    #[default]
    Unavailable,
    /// Navigation is off and no device is in use, so none is looked for.
    Disabled,
    Searching,
    Calibrating,
    Connected,
    OpenFailed,
    Disconnected,
    Error,
}

impl Status {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unavailable => "3D mouse input is unavailable on this platform",
            Self::Disabled => "3D mouse navigation is off",
            Self::Searching => "No supported 3D mouse found",
            Self::Calibrating => "Release the 3D mouse to calibrate its resting position",
            Self::Connected => "3D mouse connected",
            Self::OpenFailed => "3D mouse busy, possibly 3DxWare or missing device permissions",
            Self::Disconnected => "3D mouse disconnected",
            Self::Error => "3D mouse input could not be started",
        }
    }
}

#[derive(Default)]
pub struct State {
    pub settings: Settings,
    pub status: Status,
    pub device: Option<String>,
    pub detail: Option<String>,
    /// The native host consumes this request; no device I/O runs on the UI thread.
    pub calibrate_requested: bool,
    /// Device buttons held down now (bit 0 is button 1), written by the native host. The dialog
    /// highlights their rows so a user can tell which physical button is which.
    pub held: u32,
    /// The highest button number the device has reported this session (0 before any press).
    pub highest_button: u8,
}

impl State {
    /// Replaces the settings. Everything is checked first, so a refused update changes nothing.
    pub fn load_settings(&mut self, value: &Value) -> Result<(), String> {
        // serde would also read a JSON array as a struct, so `[]` would silently reset everything.
        if !value.is_object() {
            return Err("3D mouse settings must be a JSON object".into());
        }
        let mut settings: Settings = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        if !settings.pan_speed.is_finite()
            || !(0.1..=3.0).contains(&settings.pan_speed)
            || !settings.zoom_speed.is_finite()
            || !(0.1..=3.0).contains(&settings.zoom_speed)
        {
            return Err("3D mouse sensitivity must be between 0.1 and 3.0".into());
        }
        bindings::validate_buttons(&mut settings.buttons)?;
        self.settings = settings;
        Ok(())
    }

    /// Restores saved preferences. A binding this build cannot use (a command from another
    /// version, a hand edit) is dropped on its own, so it does not cost the saved sensitivities.
    pub fn load_prefs(&mut self, value: &Value) {
        if self.load_settings(value).is_ok() {
            return;
        }
        let Some(saved) = value.as_object() else { return };
        let mut rest = saved.clone();
        let buttons = rest.remove("buttons");
        if self.load_settings(&Value::Object(rest)).is_err() {
            return;
        }
        let Some(Value::Object(entries)) = buttons else { return };
        let mut kept = Buttons::new();
        for (key, entry) in entries {
            let (Ok(index), Ok(mut binding)) = (key.parse::<u8>(), serde_json::from_value::<bindings::Binding>(entry)) else { continue };
            if bindings::validate_binding(index, &mut binding).is_ok() {
                kept.insert(index, binding);
            }
        }
        self.settings.buttons = kept;
    }

    fn summary(&self) -> Value {
        json!({
            "settings": self.settings,
            "status": self.status,
            "device": self.device,
            "detail": self.detail,
            "highestButton": self.highest_button,
        })
    }
}

pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        "ui.spacemouse" => {
            if params.is_null() {
                app.ui.dialog = Some("spacemouse".into());
            } else if let Some(settings) = params.get("settings")
                && let Err(error) = app.spacemouse.load_settings(settings)
            {
                return Some(Err(error));
            }
            Some(Ok(app.spacemouse.summary()))
        }
        "ui.spacemouse.calibrate" => {
            if !matches!(app.spacemouse.status, Status::Connected | Status::Calibrating) {
                return Some(Err("Connect a 3D mouse before calibrating".into()));
            }
            app.spacemouse.calibrate_requested = true;
            Some(Ok(Value::Null))
        }
        "ui.spacemouse.navigate" => Some(navigate(app, params)),
        _ => None,
    }
}

/// One frame of fractional pan and magnification, shared by device input and the control API.
/// Quiet view updates keep model/paper/tiled/floating viewport handling in the engine and do
/// not flood ZOOM Previous's history with one entry per frame.
fn navigate(app: &mut CadApp, params: &Value) -> Result<Value, String> {
    let pan = params.get("pan").and_then(Value::as_array).filter(|p| p.len() == 2);
    let x = pan.and_then(|p| p.first()).and_then(Value::as_f64);
    let y = pan.and_then(|p| p.get(1)).and_then(Value::as_f64);
    let zoom = params.get("zoom").and_then(Value::as_f64);
    let (Some(x), Some(y), Some(zoom)) = (x, y, zoom) else { return Err("Expected {pan: [x, y], zoom: factor}".into()) };
    if !x.is_finite() || !y.is_finite() || x.abs() > 0.25 || y.abs() > 0.25 || !zoom.is_finite() || !(0.5..=2.0).contains(&zoom) {
        return Err("3D mouse navigation frame is outside its limits".into());
    }
    if !app.spacemouse.settings.enabled {
        return Ok(Value::Null);
    }
    let (width, height) = app.session.viewport_px;
    let aspect = width / height.max(1.0);
    let state = app.session.state_mut().map_err(|e| e.to_string())?;
    let view = state.view();
    let center = view.center - Vec2::new(x * view.height * aspect, y * view.height);
    let height = (view.height / zoom).clamp(1e-9, 1e12);
    if !center.is_finite() || !height.is_finite() {
        return Err("3D mouse navigation would produce an invalid view".into());
    }
    state.set_view_quiet(View { center, height, twist: view.twist });
    Ok(json!({"center": [center.x, center.y], "height": height}))
}

/// 3D Mouse window showing connection status, detected device/detail, the navigation settings and
/// the button bindings, with a Calibrate action (which stays here even if the buttons are cleared).
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("spacemouse"),
        Dialog::new(crate::tl!("3D Mouse")).resizable(true).overlay(|layer| layer.size(egui::vec2(446.0, 494.0))).opened(Bind::bound(open)),
        |ui| {
            Text::new(crate::i18n::t(app.spacemouse.status.message()).to_string()).show(ui);
            if let Some(device) = &app.spacemouse.device {
                Text::new(device.to_string()).show(ui);
            }
            if let Some(detail) = &app.spacemouse.detail {
                Text::new(detail.to_string()).show(ui);
            }
            crate::dialogs::rule(ui);
            let mut settings = app.spacemouse.settings.clone();
            let mut changed =
                Checkbox::new(Bind::bound(&mut settings.enabled)).label(crate::tl!("Enable 3D mouse navigation")).show(ui).response.changed();
            for (label, speed) in
                [(crate::tl!("Pan sensitivity"), &mut settings.pan_speed), (crate::tl!("Zoom sensitivity"), &mut settings.zoom_speed)]
            {
                changed |= SliderField::new(label, Bind::bound(speed), 0.1..=3.0).typed_decimals(4).show(ui).edit.events.landed().is_some();
            }
            changed |= Checkbox::new(Bind::bound(&mut settings.reverse_zoom)).label(crate::tl!("Reverse zoom direction")).show(ui).response.changed();
            changed |= Checkbox::new(Bind::bound(&mut settings.invert_pan_x)).label(crate::tl!("Reverse left/right pan")).show(ui).response.changed();
            changed |= Checkbox::new(Bind::bound(&mut settings.invert_pan_y)).label(crate::tl!("Reverse up/down pan")).show(ui).response.changed();
            crate::dialogs::rule(ui);
            changed |= buttons_ui::section(ui, &app.spacemouse, &mut settings);
            if changed && let Err(error) = app.run("ui.spacemouse", json!({"settings": settings})) {
                app.set_status(error);
            }
            crate::dialogs::rule(ui);
            if Button::new(crate::tl!("Calibrate"))
                .enabled(matches!(app.spacemouse.status, Status::Connected | Status::Calibrating))
                .show(ui)
                .response
                .clicked()
            {
                let _ = app.run("ui.spacemouse.calibrate", Value::Null);
            }
            Text::new(crate::tl!("Move sideways to pan; push/pull or twist to zoom.")).show(ui);
            Text::new(crate::tl!("Press a device button to find its row. Calibrate always stays available here.")).show(ui);
        },
    );
}

#[cfg(test)]
mod tests;
