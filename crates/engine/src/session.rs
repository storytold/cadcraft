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

/// What is pending at a command's prompt besides the prompt itself, kept while a transparent
/// command runs inside the command ([`Session::suspended`]).
#[derive(Default)]
pub(crate) struct PendingInput {
    point_mods: Vec<pointmod::Frame>,
    window: Option<PendingWindow>,
    select_mode: Option<select::SelectMode>,
    select_single: bool,
    /// LASTPOINT and its Z, when it is the first point of the innermost modifier.
    last_point: Option<(Vec2, (Vec2, f64))>,
}
