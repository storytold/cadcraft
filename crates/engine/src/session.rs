use super::doc_state::{DocState, Snapshot};
use super::error::{EngineError, Result};
use super::running::{PendingWindow, Running};
use super::view::View;
use super::{
    Arc, Bounds2, Drag, Drawing, Entity, Handle, Input, Origin, Prompt, Session, Space, Step, Value, Vec2, Vec3, assoc, cmd, find_command, guard,
    lisp, pointmod, prompt, select, snap, sysvars, units,
};

mod checkpoint;
mod cmdline;
mod execute;
mod files;
mod interactive;
mod picking;
mod zoom;

pub use checkpoint::Checkpoint;
pub(crate) use picking::group_10;

/// What is pending at a command's prompt besides the prompt itself, kept while a transparent
/// command runs inside the command ([`Session::suspended`]).
#[derive(Default)]
pub(crate) struct PendingInput {
    /// Where the points below were given ([`Session::pick_space`]).
    space: Option<(u64, u64, Space, Option<Handle>, u64)>,
    point_mods: Vec<pointmod::Frame>,
    point_mod_fallbacks: Vec<Option<pointmod::Frame>>,
    window: Option<PendingWindow>,
    select_mode: Option<select::SelectMode>,
    select_single: bool,
    /// LASTPOINT and its Z, unless the transparent command is there to set it.
    last_point: Option<(Vec2, (Vec2, crate::PointHeight))>,
}

impl PendingInput {
    /// [`Session::awaits_corner`] for the selection put aside here.
    pub(crate) fn awaits_corner(&self) -> bool {
        awaits_corner(self.select_mode.as_ref(), self.window.as_ref())
    }
}

/// Whether a typed selection mode or a window begun waits for a point (a group is given by name).
fn awaits_corner(mode: Option<&select::SelectMode>, window: Option<&PendingWindow>) -> bool {
    window.is_some() || mode.is_some_and(|m| m.kind != select::SelectKind::Group)
}
