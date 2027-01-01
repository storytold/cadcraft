//! UNDO control: marks, BEgin/End groups and the Control/Auto settings of one drawing, kept on top
//! of its undo stack ([`DocState::undo`]). Every command records its step through
//! [`DocState::push_undo`], so marks, groups, Control and the stack limit apply to all of them
//! alike; a command never needs to know about them.

use cadcraft_doc::Drawing;

use crate::{DocState, Snapshot};

/// The most undo steps a drawing keeps; the oldest are dropped first outside a group.
pub const MAX_UNDO: usize = 2000;
/// The most marks a drawing keeps; the oldest are dropped first.
const MAX_MARKS: usize = 1000;

/// UNDO Control: how much undo information is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Control {
    /// Full undo (the default).
    #[default]
    All,
    /// Undo is off: nothing is recorded.
    None,
    /// Only the last step can be undone.
    One,
}

/// The UNDO settings and markers of one drawing.
#[derive(Clone, Debug)]
pub struct UndoCtl {
    pub control: Control,
    /// UNDO Auto. Every command already records one undo step for all it does, so this is kept and
    /// reported (UNDOCTL) only.
    pub auto: bool,
    /// UNDO Control Combine: consecutive zooms and pans as one step. View changes record no undo
    /// steps, so this is kept and reported only.
    pub combine_view: bool,
    /// UNDO Control Layer: layer property changes as one step. Kept and reported only.
    pub combine_layer: bool,
    /// Undo-stack depths at each UNDO Mark, oldest first.
    pub marks: Vec<usize>,
    /// Undo-stack depth when the open BEgin group started.
    pub group: Option<usize>,
    /// How many of the marks were set before that group.
    pub group_marks: usize,
}

impl Default for UndoCtl {
    fn default() -> Self {
        UndoCtl { control: Control::All, auto: true, combine_view: true, combine_layer: true, marks: Vec::new(), group: None, group_marks: 0 }
    }
}

impl UndoCtl {
    /// The UNDOCTL bit code: 1 undo on, 2 only one step, 4 Auto, 8 a group is open, 16 combine
    /// zooms and pans, 32 combine layer changes.
    pub fn bits(&self) -> i64 {
        let mut b = 0;
        if self.control != Control::None {
            b |= 1;
        }
        if self.control == Control::One {
            b |= 2;
        }
        if self.auto {
            b |= 4;
        }
        if self.group.is_some() {
            b |= 8;
        }
        if self.combine_view {
            b |= 16;
        }
        if self.combine_layer {
            b |= 32;
        }
        b
    }
}

/// The last of `steps` from `start` on that is a REFCLOSE Save of an xref's file. `steps` hold the
/// drawing before each step, and `cur` is the drawing now. Ending a group keeps that step.
fn last_save(steps: &[&Drawing], cur: &Drawing, start: usize) -> Option<usize> {
    let after = |i: usize| steps.get(i + 1).copied().unwrap_or(cur);
    (start..steps.len()).rev().find(|&i| steps.get(i).is_some_and(|before| crate::cmd::blocks::refedit::saves_xref(before, after(i))))
}

impl DocState {
    /// Record an undo step (`snap` holds the drawing as it was before the change) and clear redo.
    /// UNDO Control None records nothing and One keeps just this step; the stack holds at most
    /// [`MAX_UNDO`] steps.
    pub fn push_undo(&mut self, snap: Snapshot) {
        self.redo.clear();
        match self.undo_ctl.control {
            Control::None => {
                self.undo.clear();
                return;
            }
            Control::One => {
                self.undo.clear();
                self.undo.push(snap);
                return;
            }
            Control::All => {}
        }
        // Marks above the current depth were undone; a new step makes them unreachable for good.
        let depth = self.undo.len();
        self.drop_undone_marks();
        if let Some(g) = self.undo_ctl.group
            && g > depth
        {
            self.undo_ctl.group = Some(depth);
        }
        if let Some(i) = self.evicted_step(&snap.doc) {
            self.undo.remove(i);
            for m in &mut self.undo_ctl.marks {
                *m -= usize::from(*m > i);
            }
            if let Some(g) = &mut self.undo_ctl.group {
                *g -= usize::from(*g > i);
            }
        }
        self.undo.push(snap);
    }

    /// On a full stack, prefer a state inside the group that End would discard.
    /// Keep BEgin, marks and both sides of any reference save. Joining the two
    /// adjacent steps must neither remove nor introduce a barrier.
    fn evicted_step(&self, pending: &Drawing) -> Option<usize> {
        use crate::cmd::blocks::refedit::undo_barrier;
        if self.undo.len() < MAX_UNDO {
            return None;
        }
        if let Some(start) = self.undo_ctl.group {
            for (i, pair) in self.undo.windows(2).enumerate().skip(start) {
                let after = self.undo.get(i + 2).map_or(pending, |s| &s.doc);
                if self.undo_ctl.marks.binary_search(&(i + 1)).is_err()
                    && undo_barrier(&pair[1].doc, &pair[0].doc).is_none()
                    && undo_barrier(after, &pair[1].doc).is_none()
                    && undo_barrier(after, &pair[0].doc).is_none()
                {
                    return Some(i + 1);
                }
            }
        }
        Some(0)
    }

    /// UNDO Mark at the current depth. Returns the number of marks.
    pub fn undo_mark(&mut self) -> usize {
        self.drop_undone_marks();
        let ctl = &mut self.undo_ctl;
        ctl.marks.push(self.undo.len());
        if ctl.marks.len() > MAX_MARKS {
            ctl.marks.remove(0);
            ctl.group_marks = ctl.group_marks.saturating_sub(1);
        }
        ctl.marks.len()
    }

    /// Forget the marks above the current depth: their steps were undone.
    pub(crate) fn drop_undone_marks(&mut self) {
        let depth = self.undo.len();
        let ctl = &mut self.undo_ctl;
        ctl.marks.retain(|m| *m <= depth);
        ctl.group_marks = ctl.group_marks.min(ctl.marks.len());
    }

    /// Whether the last mark was set inside the open BEgin group. Its depth alone doesn't tell: a
    /// mark set just before BEgin and one set just after it have the same.
    pub(crate) fn mark_in_group(&self) -> bool {
        let ctl = &self.undo_ctl;
        ctl.group.is_some() && ctl.marks.len() > ctl.group_marks
    }

    /// Why UNDO Back can't reach the mark it would go to (`confirm`: the start when there is none): a
    /// step on the way can't be taken back. `pending` is the drawing before a step that ending the
    /// running command will record (it may displace a step on a full stack); `routine` the steps
    /// of a running LISP routine, last first, which go before the drawing's own.
    pub(crate) fn back_barrier(&self, confirm: bool, pending: Option<&Drawing>, routine: &[&Drawing]) -> Option<String> {
        let ctl = &self.undo_ctl;
        let depth = self.undo.len();
        let mut steps: Vec<&Drawing> = self.undo.iter().map(|s| &*s.doc).chain(pending).collect();
        // Preview the same eviction as push_undo, including a step inside the group.
        let evicted = pending.and_then(|p| self.evicted_step(p));
        if let Some(i) = evicted {
            steps.remove(i);
        }
        let shifted = |m: usize| m - usize::from(evicted.is_some_and(|i| m > i));
        let mut marks: Vec<usize> = ctl.marks.iter().copied().filter(|m| *m <= depth).map(shifted).collect();
        // As Back does, unless the mark is inside the open group: end it (see `end_undo_group`).
        if let Some(start) = ctl.group.map(|g| shifted(g.min(depth)))
            && marks.len() <= ctl.group_marks
        {
            let mut first = start;
            if let Some(saved) = last_save(&steps, &self.doc, start) {
                steps.drain(start..saved);
                first = start + 1;
            }
            steps.truncate(first + 1);
            marks.retain(|m| *m <= start);
        }
        let target = match marks.last() {
            Some(m) => *m,
            None if confirm => 0,
            None => return None,
        };
        // At the mark already: nothing is taken back, the routine's steps neither.
        let own = steps.get(target..).filter(|own| !own.is_empty())?;
        let mut cur: &Drawing = &self.doc;
        for before in routine.iter().chain(own.iter().rev()) {
            if let Some(why) = crate::cmd::blocks::refedit::undo_barrier(cur, before) {
                return Some(why);
            }
            cur = before;
        }
        None
    }

    /// The marks still reachable from the current depth.
    pub fn undo_marks(&self) -> usize {
        let depth = self.undo.len();
        self.undo_ctl.marks.iter().filter(|m| **m <= depth).count()
    }

    /// UNDO BEgin: the steps from here to UNDO End become one. BEgin while a group is open ends that
    /// group first (returns true then).
    pub fn begin_undo_group(&mut self) -> bool {
        let ended = self.end_undo_group();
        self.undo_ctl.group = Some(self.undo.len());
        // A mark undone away stays for REDO, which brings it back inside the group.
        self.undo_ctl.group_marks = self.undo_marks();
        ended
    }

    /// UNDO End (also on save): collapse the steps since BEgin into one undo step. When one of them
    /// is a REFCLOSE Save that wrote an xref's file, only the steps after it are collapsed and the
    /// save's own step stays below them, so U stops there as it does without a group. Returns
    /// whether a group was open; End with no open group does nothing.
    pub fn end_undo_group(&mut self) -> bool {
        let Some(start) = self.undo_ctl.group.take() else { return false };
        let steps: Vec<&Drawing> = self.undo.iter().map(|s| &*s.doc).collect();
        let saved = last_save(&steps, &self.doc, start);
        let mut first = start;
        if let Some(saved) = saved {
            // U can't reach the group's steps before the save.
            self.undo.drain(start..saved);
            first = start + 1;
        }
        // The first step left holds the drawing as it was at BEgin, or right after the save.
        if self.undo.len() > first {
            self.undo.truncate(first + 1);
            if let Some(step) = self.undo.get_mut(first) {
                step.label = "Group".into();
            }
        }
        // States inside the group no longer exist.
        self.undo_ctl.marks.retain(|m| *m <= start);
        true
    }

    /// UNDO Control: All, None (drops all undo information) or One (keeps only the last step).
    /// Any open group and all marks are dropped when leaving All.
    pub fn set_undo_control(&mut self, c: Control) {
        self.undo_ctl.control = c;
        if c == Control::All {
            return;
        }
        self.undo_ctl.group = None;
        self.undo_ctl.marks.clear();
        self.redo.clear();
        let keep = if c == Control::One { 1 } else { 0 };
        let drop = self.undo.len().saturating_sub(keep);
        self.undo.drain(..drop);
    }
}
