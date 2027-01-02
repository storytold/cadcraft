//! Which drawing a press belongs to.
//!
//! The canvas is one widget for every drawing, and a command can put another drawing, layout or
//! viewport on it ([`OnScreen`]) at any time, also between the input hook and the canvas of one frame.
//! A button that went down on what was shown before does nothing here, wherever it comes up, and the
//! selection window or Shift+drag Zoom Window it opened goes. One that goes down here counts, also in
//! the frame of the change, but not in the frame that brings the release of one held since before the
//! change. Controls on layers above the canvas are not its concern.

use cadcraft_engine::OnScreen;
use egui::PointerButton;

use crate::CadApp;

#[derive(Default)]
pub(crate) struct Ownership {
    /// What the canvas showed at the last [`settle`]; `None` is the Start page.
    shown: Option<OnScreen>,
    /// The buttons down at the end of egui's last frame.
    down: Vec<PointerButton>,
    /// Those that went down on something shown before.
    old: Vec<PointerButton>,
    foreign: bool,
}

impl Ownership {
    /// Note the buttons down at the end of egui's last frame. Called by the input hook.
    pub(crate) fn note_buttons(&mut self, ctx: &egui::Context) {
        // The middle button moves the view, whichever it is.
        let buttons = [PointerButton::Primary, PointerButton::Secondary];
        self.down = ctx.input(|i| buttons.into_iter().filter(|b| i.pointer.button_down(*b)).collect());
        self.old.retain(|b| self.down.contains(b));
    }

    /// Whether this frame's presses, clicks and drags are not for what is shown.
    pub(crate) fn foreign(&self) -> bool {
        self.foreign
    }
}

/// `shown` is on the canvas now. Called once the frame's commands have run, before the canvas reads its
/// input.
pub(crate) fn settle(app: &mut CadApp, shown: Option<OnScreen>, ctx: &egui::Context) {
    let clicked_before = app.touch.clicked_on_another(shown.as_ref());
    let own = &mut app.canvas.ownership;
    if own.shown != shown {
        own.shown = shown;
        own.old.clone_from(&own.down);
        if app.canvas.press.take().is_some_and(|p| p.opened_window) {
            app.session.pending_window = None;
        }
        app.canvas.zoom_window = None;
    }
    own.foreign = clicked_before || !own.old.is_empty();
    ctx.input(|i| {
        for event in &i.events {
            if let egui::Event::PointerButton { button, pressed, .. } = event {
                own.old.retain(|b| b != button);
                if *pressed && own.foreign {
                    own.old.push(*button);
                }
            }
        }
    });
}

/// `resp`, of a widget of the drawing area, without what a button that went down on another drawing
/// does, and without egui's long touch (a right-click) while a touch holds a button at the crosshair.
/// It is disabled then, as a context menu also asks egui itself whether its enabled opener was clicked.
pub(crate) fn of_this_drawing(app: &CadApp, mut resp: egui::Response) -> egui::Response {
    use egui::response::Flags;
    if app.canvas.ownership.foreign {
        let drag = Flags::DRAG_STARTED | Flags::DRAGGED | Flags::DRAG_STOPPED;
        resp.flags.remove(Flags::ENABLED | Flags::CLICKED | Flags::LONG_TOUCHED | Flags::IS_POINTER_BUTTON_DOWN_ON | drag);
    }
    if app.touch.pressing() {
        resp.flags.remove(Flags::ENABLED | Flags::LONG_TOUCHED);
    }
    resp
}
