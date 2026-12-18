//! One participant's own undo and redo over a live drawing.
//!
//! A shared session replaces the window's drawing with the replica, so the engine's snapshot
//! history would take the drawing back over a peer's work and is dropped on every `Tick.applied`
//! ([`DocState::adopt_live`]). What survives here is the participant's *own* steps as change
//! sets: undoing a step replays its inverse on whatever the authoritative drawing is now, and a
//! peer's change made after the step stays. A step that no longer fits — the object it named was
//! deleted or replaced by a peer — is dropped rather than forced.
//!
//! The history is per actor by construction: a room records only the change sets this window
//! published, and the actor names whose steps these are when a reconnect hands the history to
//! the resumed room. A redo stack is cleared by a new step, as in the engine.
//!
//! [`DocState::adopt_live`]: cadcraft_engine::DocState::adopt_live

use cadcraft_collab::{Change, CollabError, TableRegistry, TableRenames, apply, diff_all};
use cadcraft_doc::Drawing;

/// One reversible step: the change set the window published and the one that takes it back.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The changes from the replica to the window as the step was published.
    pub forward: Vec<Change>,
    /// The changes that take the drawing after the step back to the drawing before it.
    pub inverse: Vec<Change>,
}

/// A participant's own steps over a live drawing, newest last.
#[derive(Clone, Debug, Default)]
pub struct LiveHistory {
    actor: String,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The drawing this participant's last undo or redo handed the window. The tick that
    /// publishes it must not record it as a new step: the undo/redo stacks already moved. The
    /// drawing is compared, not the change set: the change set of a table operation names a
    /// session record id, and the inverse computed from two drawings may name another one.
    replaying: Option<Drawing>,
}

impl LiveHistory {
    /// An empty history for `actor`.
    pub fn new(actor: impl Into<String>) -> Self {
        LiveHistory { actor: actor.into(), ..LiveHistory::default() }
    }

    /// Whose steps these are.
    pub fn actor(&self) -> &str {
        &self.actor
    }

    /// How many steps this participant can take back.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// How many steps this participant can bring again.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Forget every step: another drawing is on show, and its handles are not these.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.replaying = None;
    }

    /// Record what this window just published.
    ///
    /// `before` is the replica the step was diffed from, `after` the window it produced,
    /// `forward` the published change set and `renames` the table renames behind it. The inverse
    /// is computed here, from the two drawings, so a deletion comes back with its properties and
    /// a rename comes back reversed. Returns whether a step was added: the publish of this
    /// participant's own undo or redo is the step that already moved the stacks, and is not one.
    pub fn record(&mut self, before: &Drawing, after: &Drawing, forward: Vec<Change>, renames: &TableRenames) -> bool {
        if self.replaying.take().is_some_and(|replayed| &replayed == after) {
            return false;
        }
        let mut registry = TableRegistry::new();
        registry.reconcile(after);
        let Ok(inverse) = diff_all(after, before, &mut registry, &inverse_renames(renames)) else {
            // The two states could not be compared, so there is no step to take back. The
            // session goes on: a missing undo step is not a reason to refuse the publish.
            return false;
        };
        self.redo.clear();
        self.undo.push(Step { forward, inverse });
        true
    }

    /// Take this participant's newest step back on `drawing` and return the drawing to adopt.
    ///
    /// `None` means no step fits the shared drawing any more. Steps whose objects a peer has
    /// since deleted or replaced are dropped, and the next older step is tried.
    pub fn undo(&mut self, drawing: &Drawing) -> Option<Drawing> {
        while let Some(step) = self.undo.pop() {
            let mut next = drawing.clone();
            if apply(&mut next, &step.inverse).is_ok() {
                self.replaying = Some(next.clone());
                self.redo.push(step);
                return Some(next);
            }
        }
        None
    }

    /// Bring this participant's newest undone step again, on `drawing`.
    pub fn redo(&mut self, drawing: &Drawing) -> Option<Drawing> {
        while let Some(step) = self.redo.pop() {
            let mut next = drawing.clone();
            if apply(&mut next, &step.forward).is_ok() {
                self.replaying = Some(next.clone());
                self.undo.push(step);
                return Some(next);
            }
        }
        None
    }
}

/// The renames of the opposite direction: `a → b` becomes `b → a`, and a chain folds back to one
/// pair, so a drawing compared backwards reads a rename as the rename that undoes it.
fn inverse_renames(renames: &TableRenames) -> TableRenames {
    fn swap(pairs: &[(String, String)]) -> Vec<(String, String)> {
        pairs.iter().map(|(from, to)| (to.clone(), from.clone())).collect()
    }
    let mut inverse = TableRenames {
        layers: swap(&renames.layers),
        layouts: swap(&renames.layouts),
        linetypes: swap(&renames.linetypes),
        text_styles: swap(&renames.text_styles),
        dim_styles: swap(&renames.dim_styles),
        mleader_styles: swap(&renames.mleader_styles),
        table_styles: swap(&renames.table_styles),
        views: swap(&renames.views),
        vports: swap(&renames.vports),
        ucss: swap(&renames.ucss),
        layer_states: swap(&renames.layer_states),
        groups: swap(&renames.groups),
    };
    inverse.collapse();
    inverse
}

/// [`LiveHistory::record`] without a room, for a caller that holds a pair of drawings.
pub fn inverse_of(before: &Drawing, after: &Drawing, renames: &TableRenames) -> Result<Vec<Change>, CollabError> {
    let mut registry = TableRegistry::new();
    registry.reconcile(after);
    diff_all(after, before, &mut registry, &inverse_renames(renames))
}
