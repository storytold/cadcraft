use super::doc_state::{DocState, Snapshot};
use super::error::{EngineError, Result};
use super::running::{PendingWindow, Running};
use super::view::View;
use super::{
    Arc, Bounds2, Drag, Drawing, Entity, Handle, Input, Origin, Prompt, Session, Space, Step, Value, Vec2, Vec3, assoc, cmd, find_command, guard,
    lisp, pointmod, prompt, select, snap, sysvars, units,
};

mod cmdline;
mod execute;
mod files;
mod interactive;
mod picking;
mod zoom;

pub(crate) use picking::group_10;

impl Session {
    /// A pending selection window with a fresh identity.
    pub(crate) fn fresh_window(&mut self, corner: Vec2, during_command: bool) -> PendingWindow {
        self.window_id = self.window_id.wrapping_add(1);
        PendingWindow { id: self.window_id, corner, during_command }
    }
}

/// What is pending at a command's prompt besides the prompt itself, kept while a transparent
/// command runs inside the command ([`Session::suspended`]).
#[derive(Default)]
pub(crate) struct PendingInput {
    /// Where the points below were given ([`Session::pick_space`]).
    space: Option<(u64, u64, Space, Option<Handle>, u64)>,
    point_mods: Vec<pointmod::Frame>,
    window: Option<PendingWindow>,
    select_mode: Option<select::SelectMode>,
    select_single: bool,
    /// LASTPOINT and its Z, when a selection window, a typed selection mode or a modifier with its
    /// first point is pending.
    last_point: Option<(Vec2, (Vec2, f64))>,
}
