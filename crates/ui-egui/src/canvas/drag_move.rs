//! A press on selected geometry captures an interactive MOVE until release or cancellation.
use cadcraft_doc::Handle;
use cadcraft_engine::Input;
use cadcraft_geom::Vec2;
use egui::{Modifiers, Pos2};

use super::{Xf, grip_at, press, track_cursor};
use crate::CadApp;

#[derive(Clone, Debug)]
pub(super) struct DragMove {
    origin: Vec2,
    selection: Vec<Handle>,
    /// A switch invalidates the capture, including a switch away and back between frames.
    doc_epoch: u64,
    /// Only the command this gesture started may be previewed, committed or cancelled.
    command: Option<u64>,
    cancelled: bool,
}

pub(super) fn capture(app: &mut CadApp, xf: &Xf, pos: Pos2, mods: Modifiers) -> Option<press::Press> {
    if mods.any()
        || app.session.running.is_some()
        || app.session.prompting()
        || app.session.pending_window.is_some()
        || grip_at(app, xf, Some(pos)).is_some()
        || crate::dyngrips::at(app, xf, Some(pos)).is_some()
    {
        return None;
    }
    let st = app.session.state().ok()?;
    let origin = xf.to_world(pos);
    let aperture = app.session.settings.pickbox.max(1.0) * 1.5 / xf.scale;
    let hit = cadcraft_engine::select::pick_in(&st.doc, &st.edit_space(), st.viewport_frozen(), origin, aperture)?;
    st.selection.contains(&hit).then(|| {
        press::Press::selection_drag(
            pos,
            DragMove { origin, selection: st.selection.clone(), doc_epoch: app.session.doc_epoch, command: None, cancelled: false },
        )
    })
}

impl DragMove {
    fn owns_command(&self, app: &CadApp) -> bool {
        self.command == Some(app.session.commands_started)
            && [&app.session.running, &app.session.suspended].into_iter().flatten().any(|r| r.id == "move")
    }

    pub(super) fn check(&mut self, app: &mut CadApp, ctx: &egui::Context) {
        if !crate::keys::recording(ctx) && crate::framework::escape_pressed(ctx) {
            // The command line handles this Escape later in the frame. Cancelling MOVE here too
            // would make its second cancel clear the selection instead (#2889).
            self.cancelled = true;
            return;
        }
        if self.doc_epoch != app.session.doc_epoch
            || !ctx.input(|i| i.focused)
            || (self.command.is_some() && !self.owns_command(app))
            || (self.command.is_none() && app.session.running.is_some())
        {
            self.cancel(app);
        }
    }

    pub(super) fn cancel(&mut self, app: &mut CadApp) {
        if !self.cancelled && self.owns_command(app) {
            app.session.cancel();
        }
        self.cancelled = true;
    }

    pub(super) fn update(&mut self, app: &mut CadApp, xf: &Xf, ctx: &egui::Context, pos: Pos2, moved: bool, released: bool) {
        self.check(app, ctx);
        if self.cancelled {
            return;
        }
        if released && !moved && self.command.is_none() && app.session.running.is_none() {
            // A capture defers the ordinary click so PICKADD cannot discard the selection before
            // a drag starts. A release within tolerance still performs that original click.
            if let Err(e) = app.session.idle_click(self.origin, false) {
                app.session.echo(e.to_string());
            }
            return;
        }
        if self.command.is_none() && moved {
            app.session.set_selection(self.selection.clone());
            let result = app.session.start("move").and_then(|()| {
                // PICKFIRST off still moves the captured selection.
                if app.session.current_prompt().is_some_and(|p| p.accept.select) {
                    app.session.input(Input::Pick(self.selection.clone()))?;
                    app.session.input(Input::Enter)?;
                }
                app.session.input(Input::Point(self.origin))
            });
            self.command = Some(app.session.commands_started);
            if let Err(e) = result {
                app.session.echo(e.to_string());
                self.cancel(app);
                return;
            }
        }
        if self.owns_command(app) {
            // A transparent command retains ownership but must not receive MOVE's pointer input.
            // Release ends PAN as Enter does, then normal cursor tracking and a later click own MOVE.
            if app.session.suspended.is_some() {
                if released
                    && app.session.realtime_pan_active()
                    && let Err(e) = app.session.input(Input::Enter)
                {
                    app.session.echo(e.to_string());
                    self.cancel(app);
                }
                return;
            }
            let frame = crate::cmdline::entry_frame(app);
            track_cursor(app, Some(xf.to_world(pos)), xf, ctx, frame);
            if released {
                // Release consumes a typed point just like the ordinary click path.
                if let Some(f) = frame
                    && crate::dyninput::parse(&app.cmd.buffer, &f).is_some()
                {
                    app.cmd.clear_entry();
                }
                let result = match app.canvas.snap {
                    Some(hit) => app.session.input_snapped(hit),
                    None => app.session.input(Input::Point(app.session.cursor)),
                };
                if let Err(e) = result {
                    app.session.echo(e.to_string());
                    self.cancel(app);
                }
                app.session.set_selection(self.selection.clone());
            }
        }
    }
}
