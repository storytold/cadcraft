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

    /// Set the handles the active viewport's installed view draws for screen-derived picks;
    /// `None` lifts the restriction (no installed split viewport coverage).
    pub fn set_view_pick_handles(&mut self, handles: Option<Arc<std::collections::HashSet<Handle>>>) {
        self.view_pick_handles = handles;
    }

    /// Mark input being processed as screen-pointer input; returns the previous setting.
    pub fn set_screen_pointer(&mut self, active: bool) -> bool {
        std::mem::replace(&mut self.screen_pointer, active)
    }

    fn screen_pick_handles(&self) -> Option<&std::collections::HashSet<Handle>> {
        if self.screen_pointer { self.view_pick_handles.as_deref() } else { None }
    }

    /// Pick the topmost object in `space` at `p` shown by the active viewport's installed
    /// geometry (the canvas's pointer hover and cycling queries).
    pub fn pick_shown(&self, space: &Space, p: Vec2, aperture: f64) -> Result<Option<Handle>> {
        let d = self.pick_doc()?;
        let frozen = if *space == Space::Model { self.viewport_frozen() } else { &[] };
        Ok(select::pick_in_shown(&d, space, frozen, p, aperture, self.view_pick_handles.as_deref()))
    }

    /// Pick at a screen-derived point (or explicit input when [`Session::set_screen_pointer`] is
    /// false): object prompts and selections use this so screen picks stay within installed
    /// viewport geometry.
    pub(crate) fn pick_here(&self, space: &Space, p: Vec2, aperture: f64) -> Result<Option<Handle>> {
        let d = self.pick_doc()?;
        let frozen = if *space == Space::Model { self.viewport_frozen() } else { &[] };
        Ok(select::pick_in_shown(&d, space, frozen, p, aperture, self.screen_pick_handles()))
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
