//! How many columns the text of an MTEXT with dynamic columns takes: its estimated lines flow down
//! the columns by the rules of `layout` in `fonts/src/mtext/para.rs`.

/// The most columns the renderer lays out (`MAX_COLUMNS` in `fonts/src/mtext/para.rs`).
const MAX_COLUMNS: usize = 1_000;

/// The spacing of a paragraph: the room before and after it in text heights, and its own line
/// spacing (`None`: the entity's).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ParagraphSpacing {
    pub before: f64,
    pub after: f64,
    pub lines: Option<LineSpacing>,
}

/// How far apart lines are: `factor` times the pitch of the line's height (at least the entity's
/// when `at_least`), or of the entity's height when `exact`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LineSpacing {
    pub factor: f64,
    pub exact: bool,
    pub at_least: bool,
}

/// Where the next line goes: its column and how far down that is filled.
#[derive(Clone, Copy, Debug)]
struct Place {
    column: usize,
    filled: f64,
    /// Whether the column has no line yet.
    empty: bool,
}

/// The text flowing down the columns, one paragraph at a time.
#[derive(Debug)]
pub(crate) struct ColumnFlow<'a> {
    /// The height of each column; the last one repeats. Empty: the text has no such columns.
    heights: &'a [f64],
    /// Even with no height limit, explicit column breaks still apply.
    pub has_height_limit: bool,
    base: f64,
    spacing: LineSpacing,
    at: Place,
    started: bool,
    /// The next line starts a new column (`\N`).
    pub force: bool,
}

impl<'a> ColumnFlow<'a> {
    pub fn new(heights: &'a [f64], base: f64, spacing: LineSpacing) -> Self {
        let at = Place { column: 0, filled: 0.0, empty: true };
        let has_height_limit = heights.iter().any(|h| h.is_finite() && *h > 0.0);
        Self { heights, has_height_limit, base, spacing, at, started: false, force: false }
    }

    /// The columns the text so far takes.
    pub fn count(&self) -> usize {
        self.at.column + 1
    }

    /// The height of a column; `None` when it has no end.
    fn room(&self, column: usize) -> Option<f64> {
        self.heights.get(column).or(self.heights.last()).copied().filter(|h| h.is_finite() && *h > 0.0)
    }

    /// Put a line `height` tall, `step` below the one before it, at `at` or in the next column.
    fn put(&self, at: Place, height: f64, step: f64) -> Place {
        let full = !at.empty && at.column + 1 < MAX_COLUMNS && self.room(at.column).is_some_and(|room| at.filled + step > room + 1e-9);
        if full || at.empty {
            Place { column: at.column + usize::from(full), filled: height, empty: false }
        } else {
            // A line is at least as deep as it is tall: with a step below its height (exact or
            // tight spacing) this keeps a column that is later reached by a line that starts a
            // column at its full height from looking emptier than it can be.
            Place { filled: (at.filled + step).max(height), ..at }
        }
    }

    /// Flow a paragraph on, given the tallest two words of each of its lines.
    pub fn paragraph(&mut self, words: &[f64], own: ParagraphSpacing) {
        if self.heights.is_empty() {
            return;
        }
        if std::mem::take(&mut self.force) && !self.at.empty && self.at.column + 1 < MAX_COLUMNS {
            self.at = Place { column: self.at.column + 1, filled: 0.0, empty: true };
        }
        let LineSpacing { factor, exact, at_least } = own.lines.unwrap_or(self.spacing);
        let pitch = |height: f64| {
            let height = if exact { self.base } else { height.max(if at_least { self.base } else { 0.0 }) };
            height * 5.0 / 3.0 * factor
        };
        let before = if std::mem::replace(&mut self.started, true) { own.before * self.base } else { 0.0 };
        let tallest = words.iter().copied().fold(0.0, f64::max);
        // Every line as tall as the tallest one: exact for lines of one height, else the most it can take.
        let mut end = self.at;
        for line in 0..words.len() / 2 {
            end = self.put(end, tallest, pitch(tallest) + if line == 0 { before } else { 0.0 });
        }
        if words.iter().step_by(2).any(|own| *own < tallest) {
            let mixed = self.mixed(words, before, |height| pitch(height).max(height));
            if (mixed.column, mixed.filled) < (end.column, end.filled) {
                end = mixed;
            }
        }
        end.filled += own.after * self.base;
        self.at = end;
    }

    /// Bound the space taken when words can regroup into fewer lines. Each line costs at most
    /// the greater of its pitch and its height (the first line in a column).
    fn mixed(&self, words: &[f64], before: f64, cost: impl Fn(f64) -> f64) -> Place {
        let mut at = self.at;
        at.filled += before;
        // With one word per counted line, the heights drawn are a subsequence in the same order.
        // Keeping every word can only move the end further, since its cost covers its height.
        if words.iter().skip(1).step_by(2).all(|h| *h == 0.0) {
            for &height in words.iter().step_by(2) {
                at = self.put(at, height, cost(height));
            }
            return at;
        }

        // A counted line's words can span two drawn lines. Take the tallest possible set of
        // line heights, as in Lines::regrouped.
        let mut words = words.to_vec();
        words.sort_unstable_by(|a, b| b.total_cmp(a));
        words.truncate(words.len() / 2);
        at.empty = false;
        at.filled += words.iter().copied().map(cost).sum::<f64>();
        // The filled part plus the step that did not fit exceeds the column height. Subtract
        // that height and count the line again at the top of the next column. Each break uses
        // a different line, so k breaks can add back at most the k tallest heights.
        for height in words {
            let Some(room) = self.room(at.column) else { break };
            if at.filled <= room || at.column + 1 >= MAX_COLUMNS {
                break;
            }
            at.filled = at.filled - room + height;
            at.column += 1;
        }
        at
    }
}
