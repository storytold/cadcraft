//! Which drawing a press belongs to.
//!
//! The canvas is one widget for every drawing, and a command can put another drawing, layout or
//! viewport on it ([`OnScreen`]) between a press and its release, or between the input hook and the
//! canvas of one frame. The rule, for a mouse and for the virtual mouse of [`crate::touch`] alike: a
//! button that went down on what was shown before does nothing here, wherever it comes up. A Shift+drag
//! Zoom Window begun there goes, and so does what waits there for a second click: a selection window,
//! layout mode's grip or window, a list of a dynamic block's values. A button that goes down here is
//! this drawing's, also in the frame of the change.
//!
//! [`settle`] applies it once a frame, after the frame's commands have run and before the canvas reads
//! its input. Widgets of the drawing area take their [`egui::Response`] through [`of_this_drawing`], as
//! egui counts the release of an old press as a click on them.

use cadcraft_engine::OnScreen;
use egui::PointerButton;

use crate::CadApp;

/// The buttons that act on a drawing; the middle one moves the view, whichever it is.
const BUTTONS: [PointerButton; 2] = [PointerButton::Primary, PointerButton::Secondary];

#[derive(Default)]
pub(crate) struct Ownership {
    /// What the canvas showed at the last [`settle`]; `None` is the Start page.
    shown: Option<OnScreen>,
    /// The buttons down at the end of egui's last frame.
    down: Vec<PointerButton>,
    /// The buttons down that were pressed on something shown before.
    old: Vec<PointerButton>,
    /// This frame has a press the virtual mouse made for something shown before.
    virtual_press: bool,
    /// This frame's clicks and drags are not for what is shown.
    foreign: bool,
}

impl Ownership {
    /// Note the buttons down at the end of egui's last frame. Called by the input hook.
    pub(crate) fn note_buttons(&mut self, ctx: &egui::Context) {
        self.down = ctx.input(|i| BUTTONS.into_iter().filter(|b| i.pointer.button_down(*b)).collect());
        let down = &self.down;
        self.old.retain(|b| down.contains(b));
    }

    /// Whether the clicks and drags egui reports in this frame are of a press on another drawing.
    pub(crate) fn foreign(&self) -> bool {
        self.foreign
    }

    /// Whether the presses among this frame's events are the virtual mouse's for another drawing.
    pub(super) fn foreign_press(&self) -> bool {
        self.virtual_press
    }
}

/// `shown` is on the canvas now (`None`: the Start page). See the module docs.
pub(crate) fn settle(app: &mut CadApp, shown: Option<OnScreen>, ctx: &egui::Context) {
    let virtual_press = app.touch.clicked_on_another(shown.as_ref());
    let own = &mut app.canvas.ownership;
    let changed = own.shown != shown;
    if changed {
        own.shown = shown;
        own.old.clone_from(&own.down);
    }
    own.virtual_press = virtual_press;
    own.foreign = virtual_press || !own.old.is_empty();
    ctx.input(|i| {
        for event in &i.events {
            if let egui::Event::PointerButton { button, pressed, .. } = event {
                own.old.retain(|b| b != button);
                if *pressed && virtual_press && BUTTONS.contains(button) {
                    own.old.push(*button);
                }
            }
        }
    });
    if changed {
        let held = app.canvas.press.take().is_some_and(|p| p.opened_window);
        if held || app.session.pending_window.as_ref().is_some_and(|w| !w.during_command) {
            app.session.pending_window = None;
        }
        app.canvas.zoom_window = None;
        app.canvas.layout.cancel();
        app.canvas.dyn_menu = None;
    }
}

/// `resp`, of a widget of the drawing area, without the press, click or drag of a button that went
/// down on another drawing, and without egui's long touch (a right-click) while a touch holds a button
/// at the crosshair: that is a drag about to start. It is disabled then, as a context menu also asks
/// egui itself whether its enabled opener was clicked.
pub(crate) fn of_this_drawing(app: &CadApp, mut resp: egui::Response) -> egui::Response {
    use egui::response::Flags;
    if app.canvas.ownership.foreign {
        resp.flags.remove(
            Flags::ENABLED
                | Flags::CLICKED
                | Flags::LONG_TOUCHED
                | Flags::DRAG_STARTED
                | Flags::DRAGGED
                | Flags::DRAG_STOPPED
                | Flags::IS_POINTER_BUTTON_DOWN_ON,
        );
    }
    if app.touch.pressing() {
        resp.flags.remove(Flags::ENABLED | Flags::LONG_TOUCHED);
    }
    resp
}
