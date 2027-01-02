//! Native 3Dconnexion input. The reader publishes one latest sample, never an input queue;
//! only movement starting/stopping or status/buttons wake egui. Active motion runs at 60 Hz.

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod motion;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod search;

use cadcraft_ui_egui::{
    CadApp,
    spacemouse::{Status, bindings},
};
#[cfg(any(target_os = "windows", target_os = "linux"))]
use std::time::Duration;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

#[derive(Default)]
struct Shared {
    status: Status,
    device: Option<String>,
    detail: Option<String>,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    motion: motion::Motion,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    last_report: Option<Instant>,
    /// Buttons that went down since the last poll (bit 0 is button 1).
    pressed: u32,
    /// Buttons down now.
    held: u32,
    recalibrate: bool,
    /// The user's setting, from the last poll. Off until then, so nothing is scanned before it is known.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    enabled: bool,
}

pub struct SpaceMouse {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    last_frame: Instant,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    moving: bool,
}

impl SpaceMouse {
    pub fn start(ctx: egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            let (input, quit, context) = (Arc::clone(&shared), Arc::clone(&stop), ctx.clone());
            if let Err(error) = std::thread::Builder::new().name("spacemouse-hid".into()).spawn(move || read(input, quit, context)) {
                set_status(&shared, &ctx, Status::Error, None, Some(error.to_string()));
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let _ = ctx;
        Self {
            shared,
            stop,
            last_frame: Instant::now(),
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            moving: false,
        }
    }

    pub fn poll(&mut self, app: &mut CadApp, ctx: &egui::Context) {
        self.poll_at(app, ctx, Instant::now());
    }

    /// [`Self::poll`] at the given moment, so tests do not depend on the wall clock.
    fn poll_at(&mut self, app: &mut CadApp, ctx: &egui::Context, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last_frame).as_secs_f64().min(0.05);
        self.last_frame = now;
        let Ok(mut shared) = self.shared.lock() else { return };
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            shared.enabled = app.spacemouse.settings.enabled;
        }
        if std::mem::take(&mut app.spacemouse.calibrate_requested) {
            shared.recalibrate = true;
        }
        let changed = app.spacemouse.status != shared.status || app.spacemouse.device != shared.device || app.spacemouse.detail != shared.detail;
        app.spacemouse.status = shared.status;
        app.spacemouse.device.clone_from(&shared.device);
        app.spacemouse.detail.clone_from(&shared.detail);
        if changed && !matches!(shared.status, Status::Unavailable | Status::Disabled | Status::Searching) {
            app.set_status(cadcraft_ui_egui::i18n::tr(app.language(), shared.status.message()));
        }
        let (pressed, held) = (std::mem::take(&mut shared.pressed), shared.held);
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let motion = if shared.last_report.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(250)) {
            shared.motion
        } else {
            motion::Motion::default()
        };
        drop(shared);
        app.spacemouse.held = held;
        let highest = u8::try_from(u32::BITS - (held | pressed).leading_zeros()).unwrap_or(u8::MAX);
        app.spacemouse.highest_button = app.spacemouse.highest_button.max(highest);
        let allowed = app.spacemouse.settings.enabled
            && ctx.input(|i| i.focused)
            && !app.ui.start_tab
            && app.ui.dialog.is_none()
            && app.closing.is_none()
            && !app.shows_modal()
            && app.canvas.rect.is_some()
            && !egui::Popup::is_any_open(ctx);
        // Pressed edges run their bindings (recalibrating even when navigation is not allowed).
        let fired: Vec<_> = bindings::fired(&app.spacemouse.settings.buttons, pressed, allowed).into_iter().cloned().collect();
        for binding in fired {
            if let Err(error) = bindings::run_binding(app, &binding) {
                app.set_status(error);
            }
        }
        // A bound `ui.spacemouse.calibrate` raised the request after the check above.
        self.forward_calibrate_request(app);
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            // A button bound above may just have raised a question.
            let moving = allowed && !app.shows_modal() && motion.active();
            if moving {
                if self.moving {
                    let settings = &app.spacemouse.settings;
                    let rate = if settings.reverse_zoom { -settings.zoom_speed } else { settings.zoom_speed };
                    let flip = |inverted: bool| if inverted { -1.0 } else { 1.0 };
                    let pan = [
                        motion.pan[0] * settings.pan_speed * elapsed * flip(settings.invert_pan_x),
                        motion.pan[1] * settings.pan_speed * elapsed * flip(settings.invert_pan_y),
                    ];
                    if let Err(error) =
                        app.run("ui.spacemouse.navigate", serde_json::json!({"pan": pan, "zoom": (motion.zoom * rate * elapsed).exp()}))
                    {
                        app.set_status(error);
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(16));
            }
            self.moving = moving;
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let _ = elapsed;
    }
}

impl SpaceMouse {
    /// Passes a pending Calibrate request (the dialog button or a bound button) to the device thread.
    fn forward_calibrate_request(&self, app: &mut CadApp) {
        if std::mem::take(&mut app.spacemouse.calibrate_requested)
            && let Ok(mut shared) = self.shared.lock()
        {
            shared.recalibrate = true;
        }
    }
}

impl Drop for SpaceMouse {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn set_status(shared: &Mutex<Shared>, ctx: &egui::Context, status: Status, device: Option<String>, detail: Option<String>) {
    let Ok(mut state) = shared.lock() else { return };
    let changed = state.status != status || state.device != device || state.detail != detail;
    if !changed {
        return;
    }
    if let Some(error) = &detail {
        log::warn!("3D mouse: {error}");
    }
    state.status = status;
    state.device = device;
    state.detail = detail;
    state.motion = motion::Motion::default();
    state.last_report = None;
    // Recalibrating is often started by a button that is still down, and the device thread keeps its
    // own mask without re-reporting a steady hold, so forgetting the buttons here would lose the held
    // highlight and a press that lands before the next poll. Any other change means the device went
    // away or restarted, so its buttons are forgotten.
    if status != Status::Calibrating {
        state.pressed = 0;
        state.held = 0;
    }
    drop(state);
    ctx.request_repaint();
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn is_enabled(shared: &Mutex<Shared>) -> bool {
    shared.lock().is_ok_and(|state| state.enabled)
}

/// Waits before the next look: two seconds, or less if the app quits or the setting is off.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn retry(shared: &Mutex<Shared>, stop: &AtomicBool) {
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(50));
        if stop.load(Ordering::Relaxed) || !is_enabled(shared) {
            break;
        }
    }
}

/// Whether to scan for a device now: never while the setting is off, and at once when it is back on.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn scan_due(search: &mut search::Search, shared: &Mutex<Shared>, ctx: &egui::Context, now: Instant, nodes: impl FnOnce() -> search::Nodes) -> bool {
    if is_enabled(shared) {
        return search.due(now, nodes());
    }
    *search = search::Search::default();
    set_status(shared, ctx, Status::Disabled, None, None);
    false
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn read(shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>, ctx: egui::Context) {
    let mut search = search::Search::default();
    while !stop.load(Ordering::Relaxed) {
        if scan_due(&mut search, &shared, &ctx, Instant::now(), search::nodes) && !finds_nothing(&shared, &stop, &ctx) {
            search = search::Search::default();
        }
        retry(&shared, &stop);
    }
}

/// Scans once and reads the 3D mouse it finds until that is unplugged. Returns whether the scan
/// worked and there was no 3D mouse.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn finds_nothing(shared: &Mutex<Shared>, stop: &AtomicBool, ctx: &egui::Context) -> bool {
    // A new context lists the devices itself.
    let api = match hidapi::HidApi::new() {
        Ok(api) => api,
        Err(error) => {
            set_status(shared, ctx, Status::Error, None, Some(error.to_string()));
            return false;
        }
    };
    let device = api.device_list().find(|device| matches!(device.vendor_id(), 0x046d | 0x256f) && device.usage_page() == 1 && device.usage() == 8);
    let Some(info) = device else {
        set_status(shared, ctx, Status::Searching, None, None);
        return true;
    };
    let name = info.product_string().unwrap_or("3Dconnexion SpaceMouse").to_string();
    match info.open_device(&api) {
        Ok(device) => {
            set_status(shared, ctx, Status::Calibrating, Some(name.clone()), None);
            if let Err(error) = read_device(&device, shared, stop, ctx, &name) {
                set_status(shared, ctx, Status::Disconnected, Some(name), Some(error.to_string()));
            }
        }
        Err(error) => set_status(shared, ctx, Status::OpenFailed, Some(name), Some(error.to_string())),
    }
    false
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn read_device(device: &hidapi::HidDevice, shared: &Mutex<Shared>, stop: &AtomicBool, ctx: &egui::Context, name: &str) -> hidapi::HidResult<()> {
    let mut filter = motion::Filter::default();
    let mut buffer = [0; 64];
    let mut buttons = 0;
    while !stop.load(Ordering::Relaxed) {
        let recalibrate = if let Ok(mut state) = shared.lock() { std::mem::take(&mut state.recalibrate) } else { return Ok(()) };
        if recalibrate {
            filter.recalibrate();
            set_status(shared, ctx, Status::Calibrating, Some(name.into()), None);
        }
        let len = device.read_timeout(&mut buffer, 50)?;
        let now = Instant::now();
        let report = buffer.get(..len).and_then(motion::decode);
        let Ok(mut state) = shared.lock() else { return Ok(()) };
        let mut wake = false;
        match report {
            Some(motion::Report::Buttons(next)) => {
                // Which button does what is the UI thread's business (`bindings::fired`); the
                // device thread only reports edges and what is held.
                state.pressed |= next & !buttons;
                state.held = next;
                wake = next != buttons;
                buttons = next;
            }
            Some(motion::Report::Axes { values, mask }) => {
                let motion = filter.update(values, mask, now);
                wake = state.motion.active() != motion.active();
                state.motion = motion;
                state.last_report = Some(now);
                if filter.calibrated() && state.status != Status::Connected {
                    state.status = Status::Connected;
                    wake = true;
                }
            }
            None => {
                if state.motion.active() && state.last_report.is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_millis(250)) {
                    state.motion = motion::Motion::default();
                    wake = true;
                }
            }
        }
        drop(state);
        if wake {
            ctx.request_repaint();
        }
    }
    Ok(())
}

#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
mod tests {
    use super::*;
    use cadcraft_engine::{Session, autosave::Recoverable};
    use cadcraft_ui_egui::Services;

    /// A connected device whose cap is pushed sideways while the buttons in `pressed` go down,
    /// seen by one poll of the app `prepare` set up. Returns whether the view moved and whether a
    /// question is up afterwards, `None` if the test cannot be set up.
    fn pushing_the_cap(pressed: u32, prepare: impl FnOnce(&mut CadApp) -> Option<()>) -> Option<(bool, bool)> {
        let mut app = CadApp::new(Session::empty(), Services::default());
        app.session.new_drawing(false);
        app.session.viewport_px = (800.0, 600.0);
        app.canvas.rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
        app.ui.start_tab = false;
        prepare(&mut app)?;
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput { focused: true, ..Default::default() });
        let before = app.session.state().ok()?.view().center;
        // Motion counts only for a moment after its report, so the poll gets this same instant.
        let now = Instant::now();
        let motion = motion::Motion { pan: [1.0, 0.0], zoom: 0.0 };
        let shared = Shared { status: Status::Connected, motion, pressed, last_report: Some(now), ..Shared::default() };
        let mut mouse = SpaceMouse {
            shared: Arc::new(Mutex::new(shared)),
            stop: Arc::default(),
            last_frame: now.checked_sub(Duration::from_millis(50))?,
            moving: true,
        };
        mouse.poll_at(&mut app, &ctx, now);
        let moved = app.session.state().ok()?.view().center != before;
        ctx.end_pass().textures_delta.clear(); // no renderer here
        Some((moved, app.shows_modal()))
    }

    #[test]
    fn the_cap_does_not_move_the_drawing_behind_a_question() {
        assert_eq!(pushing_the_cap(0, |_| Some(())), Some((true, false)), "it moves the view otherwise");
        let behind_recovery = pushing_the_cap(0, |app| {
            app.recovery.items = vec![Recoverable { path: "plan.sv$".into(), drawing: "Plan.dxf".into(), modified: 0, bytes: 0 }];
            Some(())
        });
        assert_eq!(behind_recovery, Some((false, true)));
    }

    #[test]
    fn a_button_that_raises_a_question_stops_the_cap_in_the_same_poll() {
        // Button 1 closes a drawing with unsaved changes, so it asks first.
        let pressed_close = pushing_the_cap(1, |app| {
            app.run("circle", serde_json::json!({"center": [0, 0], "radius": 2})).ok()?;
            app.spacemouse.settings.buttons.insert(1, bindings::Binding::new("close"));
            Some(())
        });
        assert_eq!(pressed_close, Some((false, true)));
    }

    #[test]
    fn no_scan_while_the_setting_is_off_and_one_at_once_when_it_is_back_on() {
        let mut app = CadApp::new(Session::empty(), Services::default());
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut mouse = SpaceMouse { shared: Arc::default(), stop: Arc::default(), last_frame: now, moving: false };
        let mut search = search::Search::default();
        // The time stands still, so only the setting can ask for another scan.
        let mut scans = |enabled: bool| {
            app.spacemouse.settings.enabled = enabled;
            mouse.poll_at(&mut app, &ctx, now);
            let mut listed = false;
            let due = scan_due(&mut search, &mouse.shared, &ctx, now, || {
                listed = true;
                None
            });
            (due, listed)
        };
        assert_eq!(scans(true), (true, true));
        assert_eq!(scans(true), (false, true), "not again right away");
        assert_eq!(scans(false), (false, false), "the devices are not even listed");
        assert_eq!(scans(true), (true, true));
    }

    fn connected_with_buttons(held: u32, pressed: u32) -> Mutex<Shared> {
        Mutex::new(Shared { status: Status::Connected, device: Some("SpaceNavigator".into()), held, pressed, ..Shared::default() })
    }

    #[test]
    fn recalibrating_keeps_the_held_and_pressed_buttons() {
        // Button 2 (bound to calibrate) is held while button 1 was just pressed and not yet polled.
        let shared = connected_with_buttons(0b10, 0b01);
        set_status(&shared, &egui::Context::default(), Status::Calibrating, Some("SpaceNavigator".into()), None);
        let state = shared.lock().expect("lock");
        assert_eq!(state.status, Status::Calibrating);
        assert_eq!((state.held, state.pressed), (0b10, 0b01), "buttons survive a recalibration");
    }

    #[test]
    fn losing_or_failing_the_device_forgets_the_buttons() {
        for status in [Status::Disconnected, Status::OpenFailed, Status::Error, Status::Searching] {
            let shared = connected_with_buttons(0b10, 0b01);
            set_status(&shared, &egui::Context::default(), status, None, None);
            let state = shared.lock().expect("lock");
            assert_eq!((state.held, state.pressed), (0, 0), "{status:?} clears the buttons");
        }
    }
}
