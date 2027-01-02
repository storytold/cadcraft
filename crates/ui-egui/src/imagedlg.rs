//! The Adjust Image window (IMAGEADJUST, double-click on an image): a second view of the
//! **running** command, as the Array window is. The command line keeps its prompts; the window
//! reads and writes the values the command holds, and the canvas shows the images with them.
//! OK keeps them as one undo step, Cancel or Esc leaves the drawing as it was.

use cadcraft_engine::ImageSettings;
use cadcraft_engine::properties::VARIES;
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _};

use crate::CadApp;
use crate::theme::Tokens;

const DIALOG: &str = "imageadjust";

/// Start the command and ask for its window, which shows once the command has images: at once
/// when some are selected.
pub fn open(app: &mut CadApp) {
    // The session, not `CadApp::start`: that one would come back here through the UI commands.
    if let Err(e) = app.session.start(DIALOG) {
        app.session.echo(e.to_string());
        return;
    }
    app.image_dlg = true;
    app.image_dlg_started = Some(app.session.last_command_number);
    resume(app);
}

/// Whether the command Enter repeats is IMAGEADJUST with its window, so that repeating it opens the window again.
/// -IMAGEADJUST has the same name in the session but stays on the command line.
pub fn owns_repeat(app: &CadApp) -> bool {
    app.image_dlg_started == Some(app.session.repeat_command_number())
}

/// Double-click on image `h`: its window at once, whatever PICKFIRST says. An image on a locked
/// layer opens none; the command has said why.
pub fn open_on(app: &mut CadApp, h: cadcraft_doc::Handle) {
    let ready = |app: &CadApp| app.session.image_adjust().is_none_or(|a| !a.images.is_empty());
    app.session.set_selection(vec![h]);
    open(app);
    if !ready(app) && !app.session.settings.pickfirst {
        for i in [cadcraft_engine::Input::Pick(vec![h]), cadcraft_engine::Input::Enter] {
            if let Err(e) = app.session.input(i) {
                app.session.echo(e.to_string());
            }
        }
        resume(app);
    }
    if !ready(app) {
        app.session.cancel();
        app.image_dlg = false;
    }
}

/// Every frame: show the window when the command it was asked for has its images, and close it
/// when that command has ended.
pub fn resume(app: &mut CadApp) {
    if !app.image_dlg {
        return;
    }
    match app.session.image_adjust() {
        // The window goes with its command: left open it would start the command again.
        None => {
            app.image_dlg = false;
            if app.ui.dialog.as_deref() == Some(DIALOG) {
                app.ui.dialog = None;
            }
        }
        Some(a) if a.images.is_empty() => {}
        Some(_) => {
            if app.ui.dialog.is_none() {
                app.ui.dialog = Some(DIALOG.into());
            }
        }
    }
}

/// One setting: a slider and a box to type in, both named by the label. `value` is `None` where
/// the images differ; it stays so until it is changed.
fn setting(ui: &mut egui::Ui, label: &str, value: &mut Option<u8>, rest: u8) -> egui::Response {
    let caption = ui.label(label);
    let mut v = value.unwrap_or(rest);
    let varies = value.is_none();
    let slider = ui.add(egui::Slider::new(&mut v, 0..=100).show_value(false)).labelled_by(caption.id);
    // A number typed where the images differ counts whatever it is, also the one the slider rests
    // on: the box starts between two whole numbers, which nothing typed is equal to.
    let mut typed = f64::from(v) + if varies { 0.25 } else { 0.0 };
    let field = egui::DragValue::new(&mut typed)
        .range(0..=100)
        .max_decimals(0)
        .custom_formatter(move |n, _| if varies { crate::i18n::t(VARIES).to_string() } else { format!("{n:.0}") });
    let field = ui.add(field).labelled_by(caption.id);
    if field.changed() {
        *value = Some(typed.round() as u8);
    } else if slider.changed() || (varies && slider.is_pointer_button_down_on()) {
        *value = Some(v);
    }
    ui.end_row();
    slider
}

enum Action {
    None,
    Ok,
    Cancel,
}

/// Draw the window while `app.ui.dialog == Some("imageadjust")`.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    // Opened by name (the control channel), or the command ended elsewhere (Enter or Esc on the
    // command line, another command, another drawing).
    if app.session.image_adjust().is_none() && !app.image_dlg {
        *open = false;
        self::open(app);
        *open = app.session.image_adjust().is_some_and(|a| !a.images.is_empty());
        return;
    }
    let Some(live) = app.session.image_adjust().filter(|a| !a.images.is_empty()) else {
        app.image_dlg = false;
        *open = false;
        return;
    };
    // A transparent command holds this one up: the window waits.
    let waiting = app.session.running.as_ref().is_none_or(|r| r.machine.image_adjust().is_none());
    let was = live.set.over(live.shared);
    let mut shown = was;
    let mut reset = false;
    // An Esc pressed with the keyboard in the window: egui's key from a field, the window's cancel from a button.
    // With nothing focused the command line took it first and the command is gone by now.
    let mut action = if crate::framework::escape_pressed(ctx) { Action::Cancel } else { Action::None };
    egui::Window::new(crate::tl!("Adjust Image")).id(egui::Id::unique("image_adjust")).open(open).collapsible(false).resizable(false).show(
        ctx,
        |ui| {
            ui.add_enabled_ui(!waiting, |ui| {
                if live.images.len() > 1 {
                    ui.label(crate::tf!("{count} images", count = live.images.len()));
                }
                egui::Grid::new("image_adjust_settings").num_columns(3).spacing(egui::vec2(12.0, 6.0)).show(ui, |ui| {
                    let first = setting(ui, crate::tl!("Brightness"), &mut shown.brightness, 50);
                    setting(ui, crate::tl!("Contrast"), &mut shown.contrast, 50);
                    setting(ui, crate::tl!("Fade"), &mut shown.fade, 0);
                    // The window takes the keyboard when it opens.
                    let id = egui::Id::unique("image_adjust_focus");
                    let pass = ctx.cumulative_pass_nr();
                    if ctx.data(|d| d.get_temp::<u64>(id)).is_none_or(|last| last.saturating_add(1) < pass) {
                        first.request_focus();
                    }
                    ctx.data_mut(|d| d.insert_temp(id, pass));
                });
                if [live.shared.brightness, live.shared.contrast, live.shared.fade].contains(&None) {
                    ui.colored_label(Tokens::get().text_dim, crate::tl!("*VARIES* values stay as each image has them until you change them."));
                }
                crate::dialogs::rule(ui);
                ui.horizontal(|ui| {
                    if Button::new(crate::tl!("OK")).show(ui).clicked() {
                        action = Action::Ok;
                    }
                    if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                        action = Action::Cancel;
                    }
                    if Button::new(crate::tl!("Reset")).tooltip(crate::tl!("Show the images as their files have them")).show(ui).clicked() {
                        reset = true;
                    }
                });
            });
        },
    );
    // Only what was changed here is set: a value left alone stays each image's own.
    let edited = |new: Option<u8>, was: Option<u8>| new.filter(|_| new != was);
    let edits = if reset {
        ImageSettings::DEFAULT
    } else {
        ImageSettings {
            brightness: edited(shown.brightness, was.brightness),
            contrast: edited(shown.contrast, was.contrast),
            fade: edited(shown.fade, was.fade),
        }
    };
    // Reset counts also when nothing is left to reset: a value still being worked out for a prompt must not come after it.
    if reset || edits.over(live.set) != live.set {
        // A value the frames are working out for a prompt comes first, and stays unless it was
        // for the setting changed here.
        app.session.lisp_settle_answer();
        if let Some(now) = app.session.image_adjust() {
            app.session.set_image_adjust(edits.over(now.set));
        }
        // The canvas is drawn before the window: show the new values on the next frame.
        ctx.request_repaint();
    }
    match action {
        Action::Ok => {
            if let Err(e) = app.session.commit_image_adjust() {
                app.session.echo(e.to_string());
            }
        }
        Action::Cancel => app.session.cancel(),
        // The window's X.
        Action::None if !*open => app.session.cancel(),
        Action::None => return,
    }
    app.image_dlg = false;
    *open = false;
}
