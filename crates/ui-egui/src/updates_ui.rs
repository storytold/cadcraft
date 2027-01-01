//! One background update check at startup, the "Update and Restart" prompt, and Help ▸ Check for
//! Updates… (desktop only; the web build is always the latest). The flow itself is
//! `craft::update::updater::Updater`; its dialogs run on [`CadApp::framework_dialogs`].

use craft::ui::dialog::{Alert, DialogResult, HostedAlert};
use craft::update::stack_dialogs::{CheckChoice, UpdateCheckDialog, UpdatePromptDialog};
use craft::update::updater::{Action, Status, Updater};

use crate::CadApp;

/// The version this build reports to the update check.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the update check and prompt are doing between frames.
pub struct Runtime {
    updater: Updater,
    /// Whether the host asked for a startup check (see [`CadApp::enable_update_check`]).
    enabled: bool,
    /// Custom development packages can opt out of stock release replacement.
    disabled: bool,
    /// Help ▸ Check for Updates… was chosen; the next frame's `tick` starts it with the context.
    check_requested: bool,
    /// The current result was already written to the command history.
    result_echoed: bool,
}

impl Default for Runtime {
    fn default() -> Self {
        Self { updater: Updater::new(&crate::UPDATE_APP, VERSION), enabled: false, disabled: false, check_requested: false, result_echoed: false }
    }
}

impl CadApp {
    /// Turn on the startup update check (the desktop host does; tests and the web build do not).
    pub fn enable_update_check(&mut self) {
        self.updates_rt.enabled = !self.updates_rt.disabled;
    }

    /// Turn off every update check, the startup one and Help ▸ Check for Updates… (the desktop host
    /// does with `CADCRAFT_DISABLE_UPDATES` on).
    pub fn disable_updates(&mut self) {
        self.updates_rt.disabled = true;
        self.updates_rt.enabled = false;
    }
}

/// Help ▸ Check for Updates…: check now, and show the result when there is nothing newer.
pub fn check_now(app: &mut CadApp) {
    if app.updates_rt.disabled {
        app.session.echo(disabled_notice());
        // In a window too, which shows even when the Start page is open or the command line is hidden.
        app.framework_dialogs.open(HostedAlert::new(Alert::new(crate::tl!("Check for Updates"), disabled_notice())));
        return;
    }
    app.updates_rt.check_requested = true;
    app.updates_rt.result_echoed = false;
}

/// Whether the startup check runs: the host asked for it and the user did not turn it off
/// (Options ▸ User Preferences, `checkUpdatesAtStart`).
fn checks_at_start(app: &CadApp) -> bool {
    app.updates_rt.enabled && app.options.check_updates_at_start
}

/// Start the checks and collect the answers.
pub fn tick(app: &mut CadApp, ctx: &egui::Context) {
    let at_start = checks_at_start(app);
    let rt = &mut app.updates_rt;
    if rt.disabled {
        return;
    }
    if std::mem::take(&mut rt.check_requested) {
        rt.updater.check_now();
    } else if at_start {
        rt.updater.check_at_start();
    }
    rt.updater.tick(ctx);
    let outcome = match rt.updater.status() {
        Status::UpToDate => Some(crate::tl!("CADCraft is up to date.")),
        Status::Failed(_) => Some(crate::tl!("Could not check for updates.")),
        _ => None,
    };
    if let Some(message) = outcome
        && !std::mem::replace(&mut rt.result_echoed, true)
    {
        app.session.echo(message);
    }
}

/// Whether the check result window shows: for every status but idle (a requested check, and the
/// first start after an update, which reports that it installed or why it failed), and never
/// over the startup prompt.
fn result_window_shows(status: &Status, prompt_open: bool) -> bool {
    !prompt_open && !matches!(status, Status::Idle)
}

/// One pass of the update flow, before the dialog host runs ([`CadApp::run_framework_dialogs`]): answers the
/// check result dialog closed in the last pass, drives the startup prompt, and keeps the result dialog open and
/// current while the updater has something to report.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    if app.updates_rt.disabled {
        // Save Changes is drawn below the notice, so the notice closes for it.
        if app.closing.is_some() {
            app.framework_dialogs.cancel::<HostedAlert>(ctx);
        }
        // The notice has one answer, and nothing follows it.
        app.framework_dialogs.take::<HostedAlert>();
        return;
    }
    // An update the user is asking for closes the app with drawings unsaved: the close path asks Save / Don't Save /
    // Cancel about each. With the prompt dismissed (Later), a finished installation waits until nothing is unsaved.
    let clean = !app.session.docs.iter().any(|d| d.is_dirty());
    let mut may_close = clean || app.updates_rt.updater.prompt_open();
    // Answered before the dialog is kept open below, so a dismissed result does not open again at once.
    match app.framework_dialogs.take::<UpdateCheckDialog>() {
        Some(DialogResult::Ok(CheckChoice::CheckNow | CheckChoice::CheckAgain)) => {
            app.updates_rt.result_echoed = false;
            app.updates_rt.check_requested = true;
        }
        // The `run` below asks the window to close.
        Some(DialogResult::Ok(CheckChoice::RestartToUpdate)) => {
            app.updates_rt.updater.restart_to_update();
            may_close = true;
        }
        Some(DialogResult::Ok(CheckChoice::Update)) => {
            app.updates_rt.updater.request_install(true);
        }
        Some(DialogResult::Ok(CheckChoice::Download)) => ctx.open_url(egui::OpenUrl::new_tab(crate::UPDATE_APP.releases_url())),
        // Close, Esc and the close box dismiss the outcome it showed.
        Some(_) => app.updates_rt.updater.dismiss_status(),
        None => {}
    }
    match app.updates_rt.updater.run(&mut app.framework_dialogs, may_close) {
        Action::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
        // The guarded close path asks about unsaved changes. The install helper starts when the
        // app exits and drops the updater.
        Action::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        _ => {}
    }
    // Save Changes is drawn below the framework dialogs, so the update windows close for it. If it is cancelled, the
    // update stays ready and installs at the next exit.
    let closing = app.closing.is_some();
    if closing {
        app.framework_dialogs.cancel::<UpdatePromptDialog>(ctx);
    }
    let rt = &app.updates_rt;
    let shows = !closing && result_window_shows(rt.updater.status(), rt.updater.prompt_open());
    if shows && !app.framework_dialogs.is_open::<UpdateCheckDialog>() {
        app.framework_dialogs.open(UpdateCheckDialog::new(VERSION));
    }
    let updater = &app.updates_rt.updater;
    let (status, installing, message) = (updater.status().clone(), updater.is_installing(), updater.status_message());
    if let Some(dialog) = app.framework_dialogs.get_mut::<UpdateCheckDialog>() {
        dialog.set_status(status);
        dialog.set_installing(installing);
        dialog.set_message(message);
    }
    // The prompt taking over dismisses the outcome the dialog showed.
    if !shows && app.framework_dialogs.is_open::<UpdateCheckDialog>() {
        app.framework_dialogs.cancel::<UpdateCheckDialog>(ctx);
    }
}

/// What Help ▸ Check for Updates… says in a build with updates turned off, in the UI language.
fn disabled_notice() -> &'static str {
    crate::tl!("Release updates are disabled for this development build.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_opt_out_blocks_startup_and_manual_release_checks() {
        let mut app = crate::CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.disable_updates();
        app.enable_update_check();
        assert!(!app.updates_rt.enabled);
        check_now(&mut app);
        assert!(!app.updates_rt.check_requested);
        // The answer is a window, not only a command-history line.
        assert!(app.framework_dialogs.is_open::<HostedAlert>());
        let ctx = egui::Context::default();
        tick(&mut app, &ctx);
        assert!(matches!(app.updates_rt.updater.status(), Status::Idle));
        // No check-result window either: with updates off the updater stays idle.
        assert!(!result_window_shows(app.updates_rt.updater.status(), app.updates_rt.updater.prompt_open()));
    }

    /// The notice closes with Esc as with its OK button, and doesn't come back by itself.
    #[test]
    fn the_notice_of_a_build_without_updates_closes_with_esc() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.disable_updates();
        check_now(&mut app);
        for _ in 0..3 {
            frame(&mut app, &ctx);
        }
        assert!(app.framework_dialogs.shows_modal(), "the notice stays until it is answered");
        let key = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame_with(&mut app, &ctx, vec![key]);
        for _ in 0..3 {
            frame(&mut app, &ctx);
        }
        assert!(!app.framework_dialogs.is_open::<HostedAlert>());
    }

    /// Closing the app with unsaved work closes the notice, which would cover Save Changes.
    #[test]
    fn the_notice_of_a_build_without_updates_gives_way_to_save_changes() {
        let ctx = egui::Context::default();
        let mut app = unsaved_with_update_ready(&ctx);
        app.disable_updates();
        check_now(&mut app);
        frame(&mut app, &ctx);
        assert!(app.framework_dialogs.shows_modal());
        assert!(app.request_quit(), "the close waits for an answer");
        for _ in 0..2 {
            frame(&mut app, &ctx);
        }
        assert!(!app.framework_dialogs.shows_modal(), "no notice over Save Changes");
        assert!(app.close_prompt().is_some());
    }

    #[test]
    fn result_window_shows_every_status_but_idle() {
        let shown = [
            Status::Checking,
            Status::UpToDate,
            Status::Failed("no network".into()),
            Status::Installing,
            Status::Ready,
            Status::Managed,
            Status::Updated("0.2.0".into()),
            Status::InstallFailed("disk full".into()),
        ];
        for status in &shown {
            assert!(result_window_shows(status, false), "{status:?}");
            assert!(!result_window_shows(status, true), "{status:?} over the prompt");
        }
        assert!(!result_window_shows(&Status::Idle, false));
    }

    /// One pass of the update flow and the framework dialogs. Returns whether the app asked the window to close.
    fn frame(app: &mut CadApp, ctx: &egui::Context) -> bool {
        frame_with(app, ctx, Vec::new())
    }

    /// [`frame`] with input `events`.
    fn frame_with(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>) -> bool {
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            show(app, ui.ctx());
            app.run_framework_dialogs(ui);
        });
        out.textures_delta.clear();
        out.viewport_output.get(&egui::ViewportId::ROOT).is_some_and(|v| v.commands.contains(&egui::ViewportCommand::Close))
    }

    /// An app with one unsaved drawing and an update that installs at the exit.
    fn unsaved_with_update_ready(ctx: &egui::Context) -> CadApp {
        crate::framework::install_headless(ctx);
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.execute("circle", &serde_json::json!({ "center": [0, 0], "radius": 1 })).unwrap();
        assert!(app.session.docs.iter().any(|d| d.is_dirty()));
        let release = craft::update::Release {
            tag: "v99.0.0".into(),
            version: None,
            name: "CADCraft v99.0.0".into(),
            published_at: None,
            html_url: String::new(),
            notes: String::new(),
            prerelease: false,
            assets: Vec::new(),
            repo: String::new(),
        };
        app.updates_rt.updater = Updater::ready_for_tests(&crate::UPDATE_APP, VERSION, release, || Ok(()));
        app
    }

    /// Choose Restart to Update in the check's result; the frame that takes it asks the window to close.
    fn restart_to_update(app: &mut CadApp, ctx: &egui::Context) {
        check_now(app);
        tick(app, ctx);
        assert!(matches!(app.updates_rt.updater.status(), Status::Ready));
        assert!(!frame(app, ctx), "a ready update closes nothing by itself");
        app.framework_dialogs.get_mut::<UpdateCheckDialog>().unwrap().set_choice(CheckChoice::RestartToUpdate);
        assert!(app.framework_dialogs.confirm::<UpdateCheckDialog>(ctx), "Restart to Update");
        assert!(frame(app, ctx), "the window is asked to close");
        assert!(app.request_quit(), "the close waits for an answer");
        assert!(app.close_prompt().is_some(), "Save Changes asks about the drawing");
    }

    /// Restart to Update with a drawing unsaved closes through Save Changes. Cancel keeps the drawing and the update.
    #[test]
    fn restart_to_update_with_unsaved_work_asks_to_save() {
        let ctx = egui::Context::default();
        let mut app = unsaved_with_update_ready(&ctx);
        restart_to_update(&mut app, &ctx);
        for _ in 0..2 {
            frame(&mut app, &ctx);
            assert!(!app.framework_dialogs.shows_modal(), "no update window over Save Changes");
        }
        app.answer_close(crate::closing::Choice::Cancel);
        assert!(app.session.docs.iter().any(|d| d.is_dirty()), "the drawing is kept");
        assert!(!frame(&mut app, &ctx), "a cancelled close is not asked again");
        check_now(&mut app);
        tick(&mut app, &ctx);
        assert!(matches!(app.updates_rt.updater.status(), Status::Ready), "the update is still ready");
    }

    /// Don't Save goes on to the exit, where the update installs.
    #[test]
    fn restart_to_update_without_saving_quits() {
        let ctx = egui::Context::default();
        let mut app = unsaved_with_update_ready(&ctx);
        restart_to_update(&mut app, &ctx);
        app.answer_close(crate::closing::Choice::Discard);
        assert!(app.quit_requested && app.quit_confirmed);
    }

    /// With no window of the updater open, a finished installation does not interrupt unsaved work.
    #[test]
    fn a_dismissed_update_waits_for_unsaved_work() {
        let ctx = egui::Context::default();
        let mut app = unsaved_with_update_ready(&ctx);
        app.updates_rt.updater.restart_to_update();
        assert!(!frame(&mut app, &ctx), "the drawing is unsaved");
        app.session.docs.clear();
        assert!(frame(&mut app, &ctx), "nothing is unsaved any more");
    }

    /// The startup check runs only where the host enabled it and the user did not turn it off;
    /// the choice is kept in the profile and set through the OPTIONS JSON form.
    #[test]
    fn the_startup_check_can_be_turned_off() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        assert!(!checks_at_start(&app), "tests and the web never check");
        app.enable_update_check();
        assert!(checks_at_start(&app), "on by default");
        let r = app.run("options", serde_json::json!({ "checkUpdatesAtStart": false })).unwrap();
        assert_eq!(r["checkUpdatesAtStart"], false);
        assert!(!checks_at_start(&app));
        assert!(app.run("options", serde_json::json!({ "checkUpdatesAtStart": "no" })).is_err());
        // Kept across restarts.
        let profile = app.profile_json();
        let mut next = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        next.enable_update_check();
        next.load_profile(&profile);
        assert!(!checks_at_start(&next));
        // Reset to Defaults turns it back on.
        app.run("options", serde_json::json!({ "reset": true })).unwrap();
        assert!(checks_at_start(&app));
    }
}
