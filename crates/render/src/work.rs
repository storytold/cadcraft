//! A checked work and output budget for bounded geometry queries: image-edge clipping and
//! image-position selection's composed text regions.
//!
//! A value can sit under many nested clips, and composing the triangles it keeps cuts the pieces
//! again and again: triangulating a difference, clipping every piece against a region, and
//! writing the result. Both the work and the lists that hold it must be bounded **inside** each
//! operation. A spend the budget refuses stops the whole composition, so a probe never receives a
//! partial region, drops a clip, or lets a hostile clip graph run unbounded.

/// One geometry query's work allowance and largest intermediate or output list. Share the same
/// budget across all segments and regions; a refused operation returns no partial geometry.
#[derive(Clone, Debug)]
pub struct WorkBudget {
    /// Work units the composition may spend.
    limit: usize,
    /// Work units spent so far, charged before the work they stand for.
    spent: usize,
    /// The most vertices any intermediate or result list reached.
    peak: usize,
    /// The most vertices one list may hold.
    out_cap: usize,
}

impl WorkBudget {
    /// A budget of `limit` work units whose lists stay within `out_cap` vertices.
    pub fn new(limit: usize, out_cap: usize) -> WorkBudget {
        WorkBudget { limit, spent: 0, peak: 0, out_cap }
    }

    /// Charge `units` before the scan, allocation or write they stand for; false once the budget
    /// is spent, so the caller refuses the whole composition.
    pub fn spend(&mut self, units: usize) -> bool {
        self.spent = self.spent.saturating_add(units);
        self.spent <= self.limit
    }

    /// Charge `verts` vertices appended to a list that will then hold `len`; false once the work
    /// is spent or the list would pass its output cap. The peak is recorded before the refusal,
    /// so a caller can report how much the operation tried to build.
    pub(crate) fn keep(&mut self, len: usize, verts: usize) -> bool {
        self.peak = self.peak.max(len);
        len <= self.out_cap && self.spend(verts)
    }

    /// Work charged so far, including a refused charge. No work follows that refusal.
    pub fn spent(&self) -> usize {
        self.spent
    }

    /// The most vertices any list reached.
    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        self.peak
    }

    /// The cap on one list's vertices.
    #[cfg(test)]
    pub(crate) fn out_cap(&self) -> usize {
        self.out_cap
    }
}

/// The allowance of one exact-selection renderer build. It is one [`WorkBudget`] shared by every
/// part of the build (block copies, XCLIP parts and viewport contents), plus the drawing-owned
/// style tables (text, dimension and table) the build has already paid for whole. The build
/// charges it before the work it stands for; a refusal marks the display list truncated and no
/// part continues past it.
pub(crate) struct ExactWork {
    /// The one budget every part of the build draws from.
    pub(crate) budget: std::cell::RefCell<WorkBudget>,
    /// The allowance the build started with, so the caller gets back what is left.
    limit: usize,
    /// Whether the drawing's text-style table has been paid for whole (the by-name lookup
    /// builds its lazy name index at most once per table change).
    pub(crate) text_styles_paid: std::cell::Cell<bool>,
    /// The same for the dimension-style table a generated label's style is resolved from.
    pub(crate) dim_styles_paid: std::cell::Cell<bool>,
    /// The same for the table-style table its cell styles and border styles come from.
    pub(crate) table_styles_paid: std::cell::Cell<bool>,
}

impl ExactWork {
    /// An allowance of `limit` work units.
    pub(crate) fn new(limit: usize) -> ExactWork {
        ExactWork {
            budget: std::cell::RefCell::new(WorkBudget::new(limit, crate::MAX_DISPLAY_POINTS)),
            limit,
            text_styles_paid: std::cell::Cell::new(false),
            dim_styles_paid: std::cell::Cell::new(false),
            table_styles_paid: std::cell::Cell::new(false),
        }
    }

    /// Charge `units` before the work they stand for; false once the allowance is spent.
    pub(crate) fn spend(&self, units: usize) -> bool {
        self.budget.borrow_mut().spend(units)
    }

    /// The allowance left. A refused charge records more work than the allowance held, and no
    /// later call can pass, so the balance floors at zero.
    pub(crate) fn left(&self) -> usize {
        self.limit.saturating_sub(self.budget.borrow().spent().min(self.limit))
    }
}
