use super::{Arc, Drawing, Handle, Interactive, Serialize, Vec2};

/// An interactive command in progress.
pub struct Running {
    pub id: String,
    pub machine: Box<dyn Interactive>,
    /// Undo baseline. A programmatic edit while this command waits moves it forward, so finishing
    /// does not record that edit as this command's step.
    pub before: Arc<Drawing>,
    /// The drawing this command started from. The passes after it, and whether it added objects,
    /// compare with this. `before` is only the undo step.
    pub started: Arc<Drawing>,
    pub selection_before: Vec<Handle>,
    /// The drawing this command started in. An edit in another drawing is not this command's step.
    pub doc_uid: u64,
    /// The script line that started it, when [`Session::script_report`](crate::Session::script_report) runs.
    pub line: Option<usize>,
}

/// A pending window/crossing selection started by a click on empty space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PendingWindow {
    pub corner: Vec2,
    pub during_command: bool,
}
