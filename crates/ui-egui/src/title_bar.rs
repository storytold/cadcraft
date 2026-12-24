//! Options ▸ Display ▸ Use system title bar: where the desktop leaves the window frame to the app (GNOME on
//! Wayland), the framework's title bar carries the window buttons, in the order of GNOME's `button-layout`; the
//! setting gives the window the desktop's frame instead, at once. craft-window decides the frame
//! (`policy::decide_for`), as on macOS ([`crate::framework::frame_decision`]).

use craft::host::target::Backend;
use craft::ui::runtime::windows::WindowHost;
use craft::window::policy::{self, Decision, TitleBarPref};

use crate::CadApp;

/// The window's frame for each value of Use system title bar, both decided at start-up from the desktop as it was
/// then, so the app's buttons come back in the desktop's `button-layout` order.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleBar {
    /// The frame with the setting off: the app's buttons.
    app: Decision,
    /// The frame with the setting on: the desktop's.
    system: Decision,
    /// The setting the window's frame follows now.
    applied: bool,
}

impl TitleBar {
    /// The frames for both values of the setting, or `None` to leave the frame to the desktop, as before. Only where
    /// the desktop draws no frame (a Wayland compositor without server-side decorations: GNOME) or
    /// `CADCRAFT_TITLEBAR` asks: the policy would also draw the app's buttons on desktops that frame their windows
    /// (Windows, KDE), which is a decision for the whole suite rather than this setting.
    #[must_use]
    pub fn new(app: Decision, system: Decision, system_title_bar: bool) -> Option<Self> {
        let leaves_frame_to_app = app.desktop.ssd == Some(false);
        (leaves_frame_to_app || app.overridden.is_some()).then_some(Self { app, system, applied: system_title_bar })
    }

    /// The frame the window opens with.
    #[must_use]
    pub fn decision(&self) -> &Decision {
        if self.applied { &self.system } else { &self.app }
    }

    /// `Some(true)` when `CADCRAFT_TITLEBAR` forced the app's buttons, `Some(false)` the desktop's frame; the setting
    /// then changes nothing.
    fn forced(&self) -> Option<bool> {
        self.app.overridden
    }
}

/// [`TitleBar::new`] for this desktop; `forced_x11` when the app opens its window through XWayland.
#[must_use]
pub fn decide(forced_x11: bool, system_title_bar: bool) -> Option<TitleBar> {
    let backend = if forced_x11 { Backend::X11 } else { Backend::from_env() };
    let decide = |pref| policy::decide_for(craft::window::Prefix::new("CADCRAFT"), backend, pref);
    TitleBar::new(decide(TitleBarPref::Integrated), decide(TitleBarPref::System), system_title_bar)
}

impl CadApp {
    /// The window opened with `title_bar`'s frame ([`decide`]): Use system title bar now changes it, and the title
    /// row follows it.
    pub fn set_title_bar(&mut self, title_bar: TitleBar) {
        self.integrated_titlebar = crate::framework::draws_title_row(Some(title_bar.decision()));
        self.title_bar = Some(title_bar);
    }

    /// Whether Use system title bar changes anything here: the framework decides the frame and `CADCRAFT_TITLEBAR`
    /// doesn't.
    pub(crate) fn system_title_bar_applies(&self) -> bool {
        self.title_bar.as_ref().is_some_and(|t| t.forced().is_none())
    }

    /// Follow Use system title bar at once, before the title row is drawn: the window gets the setting's frame, and
    /// the title row shows or goes with the window buttons.
    pub(crate) fn follow_title_bar(&mut self, ctx: &egui::Context) {
        let system = self.ui.system_title_bar;
        let Some(t) = self.title_bar.as_mut().filter(|t| t.forced().is_none() && t.applied != system) else { return };
        t.applied = system;
        let decision = t.decision().clone();
        self.integrated_titlebar = crate::framework::draws_title_row(Some(&decision));
        WindowHost::of(ctx).set_root_frame(decision);
    }
}

#[cfg(test)]
mod tests {
    use super::TitleBar;
    use craft::host::target::Backend;
    use craft::window::policy::{self, TitleBarPref};

    /// Both frames as GNOME on Wayland gives them: no server-side decorations and no override.
    fn gnome() -> (policy::Decision, policy::Decision) {
        let decide = |pref| {
            let mut d = policy::decide_for(craft::window::Prefix::new("CADCRAFT_TEST_UNSET"), Backend::Wayland, pref);
            d.desktop.ssd = Some(false);
            d.overridden = None;
            d
        };
        (decide(TitleBarPref::Integrated), decide(TitleBarPref::System))
    }

    #[test]
    fn only_where_the_desktop_leaves_the_frame_to_the_app() {
        let (app, system) = gnome();
        assert!(TitleBar::new(app.clone(), system.clone(), false).is_some(), "GNOME on Wayland");
        let mut framed = app.clone();
        framed.desktop.ssd = Some(true);
        assert!(TitleBar::new(framed.clone(), system.clone(), false).is_none(), "KDE and Sway draw their own frames");
        framed.overridden = Some(true);
        assert!(TitleBar::new(framed, system, false).is_some(), "CADCRAFT_TITLEBAR=app asks anyway");
    }

    #[test]
    fn the_setting_picks_the_frame_and_the_override_beats_it() {
        let (app, system) = gnome();
        let t = TitleBar::new(app.clone(), system.clone(), false).unwrap();
        assert_eq!(t.decision(), &app);
        assert_eq!(t.forced(), None);
        let t = TitleBar::new(app.clone(), system.clone(), true).unwrap();
        assert_eq!(t.decision(), &system, "Use system title bar on: the desktop's frame");
        let mut forced = app;
        forced.overridden = Some(true);
        assert_eq!(TitleBar::new(forced, system, true).unwrap().forced(), Some(true));
    }
}
