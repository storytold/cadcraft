//! The Undo option of a command that keeps running (FILLET, TRIM, OFFSET, ...): it puts back the
//! whole drawing as it was before a step. An edit made outside the command while it waits (an
//! automation call, a transparent command) is not in those snapshots, so putting one back would
//! take the edit away too. The command's Undo refuses the steps made before such an edit.

use std::sync::Arc;

use cadcraft_doc::{Drawing, EntityKind};

use crate::{Result, Session};

pub(crate) const REFUSED: &str = "Cannot undo: the drawing was changed outside this command since that step.";

/// Tells whether the drawing was changed between two inputs of one command.
/// The command calls [`Watch::enter`] before it handles an input and [`Watch::leave`] after.
#[derive(Default)]
pub(crate) struct Watch {
    /// The drawing as the command's last input left it.
    left: Option<Arc<Drawing>>,
    /// Steps were given up because of an outside edit.
    outdated: bool,
}

impl Watch {
    /// `true` when the steps the command holds were made before an outside edit: drop them.
    pub(crate) fn enter(&mut self, s: &Session, has_steps: bool) -> bool {
        let outside = has_steps && matches!((&self.left, s.state()), (Some(left), Ok(st)) if !same_but_settings(left, &st.doc));
        self.outdated |= outside;
        outside
    }

    pub(crate) fn leave(&mut self, s: &Session) {
        self.left = s.state().ok().map(|st| st.doc.clone());
    }

    /// The drawing as the command's last input left it.
    pub(crate) fn left(&self) -> Option<&Arc<Drawing>> {
        self.left.as_ref()
    }

    /// Why an empty history cannot go back past an outside edit.
    pub(crate) fn refusal(&self) -> Option<&'static str> {
        self.outdated.then_some(REFUSED)
    }

    /// What Undo says when the command holds no step.
    pub(crate) fn nothing(&self) -> &'static str {
        self.refusal().unwrap_or("Nothing to undo.")
    }
}

/// The steps one command can take back, each with what the command itself needs to go with it.
pub(crate) struct OwnUndo<T> {
    steps: Vec<(Arc<Drawing>, T)>,
    watch: Watch,
}

impl<T> Default for OwnUndo<T> {
    fn default() -> Self {
        OwnUndo { steps: Vec::new(), watch: Watch::default() }
    }
}

impl<T> OwnUndo<T> {
    pub(crate) fn enter(&mut self, s: &Session) {
        if self.watch.enter(s, !self.steps.is_empty()) {
            self.steps.clear();
        }
    }

    pub(crate) fn leave(&mut self, s: &Session) {
        self.watch.leave(s);
    }

    /// A step was made: `before` is the drawing from before it.
    pub(crate) fn push(&mut self, before: Arc<Drawing>, with: T) {
        self.steps.push((before, with));
    }

    /// The step to take back, or what to tell the user when there is none.
    pub(crate) fn pop(&mut self) -> std::result::Result<(Arc<Drawing>, T), &'static str> {
        self.steps.pop().ok_or_else(|| self.watch.nothing())
    }

    /// Keep at most `max` steps, dropping the oldest.
    pub(crate) fn keep_newest(&mut self, max: usize) {
        let extra = self.steps.len().saturating_sub(max);
        self.steps.drain(..extra);
    }

    /// Whether the command has made a step it has not taken back.
    pub(crate) fn made_steps(&self) -> bool {
        self.watch.outdated || !self.steps.is_empty()
    }
}

/// Put back the drawing of a step. Settings and viewport views are not part of a step: they stay as
/// they are now, however they were changed.
pub(crate) fn put_back(s: &mut Session, earlier: Arc<Drawing>) -> Result<()> {
    let now = s.state()?.doc.clone();
    // The drawing put back is an earlier one: names of INSERT records end with it.
    let st = s.state_mut()?;
    st.restore_drawing(earlier);
    // Readers tell drawings apart by the revision, also when nothing is written below.
    st.revision += 1;
    let mut kept = Drawing::clone(s.doc()?);
    keep_settings_and_views(&mut kept, &now);
    // Written only when it differs, so a snapshot of the command's start stays that very drawing
    // and no undo step is recorded for it.
    if kept != *s.doc()? {
        *s.doc_mut()? = kept;
    }
    Ok(())
}

/// Whether `a` and `b` differ in nothing but what [`put_back`] keeps.
fn same_but_settings(a: &Arc<Drawing>, b: &Arc<Drawing>) -> bool {
    if Arc::ptr_eq(a, b) {
        return true;
    }
    let mut a = Drawing::clone(a);
    keep_settings_and_views(&mut a, b);
    a == **b
}

/// Give `a` the settings of `b`, and every viewport of `a` the view it has in `b` (a zoom or pan
/// inside a layout viewport, or its scale, is stored in the viewport object).
fn keep_settings_and_views(a: &mut Drawing, b: &Drawing) {
    a.header = b.header.clone();
    a.parametric.settings = b.parametric.settings.clone();
    let views: Vec<_> = b
        .layouts
        .iter()
        .flat_map(|l| l.entities.iter())
        .filter_map(|e| match &e.kind {
            EntityKind::Viewport(v) => Some((e.handle, v.view_center, v.view_height, v.twist)),
            _ => None,
        })
        .collect();
    for (h, center, height, twist) in views {
        let differs = a
            .entity(h)
            .is_some_and(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.view_center != center || v.view_height != height || v.twist != twist));
        if differs {
            // The handle was just looked up, so this cannot fail.
            let _ = a.modify_entity(h, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    (v.view_center, v.view_height, v.twist) = (center, height, twist);
                }
            });
        }
    }
}
