use super::{Arc, Drawing, Handle, Interactive, Serialize, Vec2};

/// An interactive command in progress.
pub struct Running {
    pub id: String,
    pub machine: Box<dyn Interactive>,
    pub before: Arc<Drawing>,
    pub selection_before: Vec<Handle>,
    /// The command is a person's own at a clean keyword wait
    /// ([`crate::Session::lisp_takes_its_own_step`]): it holds the routine's prompt, records its
    /// own undo step, and puts the prompt back when it ends.
    pub own_step: bool,
}

/// A pending window/crossing selection started by a click on empty space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PendingWindow {
    pub corner: Vec2,
    pub during_command: bool,
}
