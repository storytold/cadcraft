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
    /// The drawing that document showed then ([`crate::DocState::shown_drawing_id`]): its own or the
    /// Block Editor's.
    pub(crate) drawing: u64,
    /// Where the points given to this command lie, once it has one. They mean nothing in another
    /// space, so the command ends at its next input there (#5072).
    pub points_in: Option<PointsIn>,
    /// Where the points kept by point modifiers (`M2P`, `TT`) lie. It counts only while one of them
    /// waits: dropped, it leaves the command as it was.
    pub mods_in: Option<PointsIn>,
    /// The script line that started it, when [`Session::script_report`](crate::Session::script_report) runs.
    pub line: Option<usize>,
}

/// The coordinates a point is in: the document, the drawing the Block Editor shows in it, and the
/// space edited. Model space is the same on the Model tab and in a viewport.
pub type PointsIn = (u64, u64, cadcraft_doc::Space);

/// A pending window/crossing selection started by a click on empty space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PendingWindow {
    pub corner: Vec2,
    pub during_command: bool,
}
