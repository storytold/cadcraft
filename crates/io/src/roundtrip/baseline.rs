//! The corpus baseline: what each corpus file's round trips are expected to lose, add or change,
//! so a run can fail on a *regression* (a file that stops opening, a route that stops saving, a
//! panic, more differences than before) while the differences already known stay reports.
//!
//! The baseline holds counts only, never the detail text of a difference, so reworded details and
//! renumbered handles don't churn it. [`Baseline::to_json`] writes one line per round trip, so a
//! change to it reads as a diff.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::corpus::{CorpusReport, FileReport, KEEP_FAILED_NOTE, RouteReport};
use super::{Category, Tally};

/// The baseline file format this build reads and writes.
pub const VERSION: u32 = 1;

/// The largest baseline file read (the file is the repository's own, but it is parsed).
pub const MAX_BYTES: u64 = 16 << 20;

/// Lost, added and changed items.
type Counts = [usize; 3];

const KINDS: [&str; 3] = ["lost", "added", "changed"];

fn counts(t: Tally) -> Counts {
    [t.lost, t.added, t.changed]
}

/// The categories with differences that count toward the regression budget.
fn totals(m: &BTreeMap<Category, Tally>) -> BTreeMap<Category, Counts> {
    m.iter().filter(|&(c, t)| *c != Category::Representation && t.total() > 0).map(|(c, t)| (*c, counts(*t))).collect()
}

/// What one round trip (one route of one file) may do.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteBaseline {
    /// Saves and reopens.
    pub ok: bool,
    /// Records the writer can't write, per type.
    #[serde(default)]
    pub not_written: BTreeMap<String, usize>,
    /// Lost, added and changed per category.
    #[serde(default)]
    pub totals: BTreeMap<Category, Counts>,
}

/// What one corpus file may do.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileBaseline {
    /// Opens.
    pub opens: bool,
    /// What the file holds that the drawing read from it doesn't, per category.
    #[serde(default)]
    pub read: BTreeMap<Category, Counts>,
    /// By route (`dwg → dxf`).
    #[serde(default)]
    pub routes: BTreeMap<String, RouteBaseline>,
}

/// The expected state of a whole corpus, by file path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    pub version: u32,
    pub files: BTreeMap<String, FileBaseline>,
}

/// What a run did compared with its baseline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Worse than the baseline, or not in it; fails the run.
    pub regressions: Vec<String>,
    /// Better than the baseline: the baseline can be lowered.
    pub improvements: Vec<String>,
}

/// What the errors of a panic say: the harness's own guard, and the DWG library, which catches
/// the panics of its reader and writer itself and reports them as these errors (or, when the
/// process that ran them died, that its worker stopped). Most of the library's say "failed on
/// this file"; the rest are listed as the pinned craft-dwg words them, each one an error it
/// gives only for a panic. When the pinned craft-dwg moves, read the list again against its source.
/// Not visible by text, so not caught here: the `catch_unwind` in `application_objects` that goes on
/// with the next record without saying so, and a panic note of the proxy conversion that the
/// library drops once it has kept six notes.
const PANIC_MARKS: [&str; 8] = [
    "CRASH (panic)",
    "failed on this file",
    "DWG worker stopped",
    "the DWG application object conversion failed",
    "the DWG proxy conversion failed",
    "the DXF proxy class conversion failed",
    "the DXF→DWG conversion failed",
    "the DWG writer failed on this drawing",
];

/// Panics reported as a note, not an error: the harness's own guard on a step that does not stop
/// a run, and the DWG library's note for one proxy record whose conversion panicked (the record
/// is left out and the rest of the file is read).
const PANIC_NOTE_MARKS: [&str; 2] = ["CRASH (panic)", "application record conversion failed"];

/// Whether a baseline's text is one a run reads back (not over [`MAX_BYTES`]).
pub fn fits(text: &str) -> bool {
    text.len() as u64 <= MAX_BYTES
}

fn is_crash_note(n: &str) -> bool {
    PANIC_NOTE_MARKS.iter().any(|m| n.contains(m))
}

fn is_crash(e: &Option<String>) -> bool {
    e.as_deref().is_some_and(|e| PANIC_MARKS.iter().any(|m| e.contains(m)))
}

impl Baseline {
    /// The baseline a run would have as its own: every file and route as it is.
    pub fn from_report(report: &CorpusReport) -> Baseline {
        let files = report
            .files
            .iter()
            .map(|f| {
                let routes = f
                    .routes
                    .iter()
                    .map(|r| {
                        (r.route.clone(), RouteBaseline { ok: r.ok(), not_written: r.not_written.clone(), totals: totals(&r.comparison.totals) })
                    })
                    .collect();
                (f.path.clone(), FileBaseline { opens: f.opened(), read: totals(&f.read.totals), routes })
            })
            .collect();
        Baseline { version: VERSION, files }
    }

    /// Parse a baseline file; a version this build doesn't read, an unknown field and a
    /// malformed file are errors.
    pub fn from_json(text: &str) -> Result<Baseline, String> {
        let b: Baseline = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if b.version != VERSION {
            return Err(format!("it is version {}, this build reads version {VERSION}", b.version));
        }
        Ok(b)
    }

    /// The baseline file's text: one line per route.
    pub fn to_json(&self) -> String {
        fn j<T: Serialize>(v: &T) -> String {
            serde_json::to_string(v).unwrap_or_else(|_| "null".into())
        }
        let mut s = format!("{{\n  \"version\": {},\n  \"files\": {{", self.version);
        for (i, (path, f)) in self.files.iter().enumerate() {
            s.push_str(if i == 0 { "\n" } else { ",\n" });
            s.push_str(&format!("    {}: {{\n      \"opens\": {},\n      \"read\": {},\n      \"routes\": {{", j(path), f.opens, j(&f.read)));
            for (k, (route, r)) in f.routes.iter().enumerate() {
                s.push_str(if k == 0 { "\n" } else { ",\n" });
                s.push_str(&format!("        {}: {}", j(route), j(r)));
            }
            s.push_str(if f.routes.is_empty() { "}\n    }" } else { "\n      }\n    }" });
        }
        s.push_str(if self.files.is_empty() { "}\n}\n" } else { "\n  }\n}\n" });
        s
    }

    /// Compare a run with this baseline.
    pub fn check(&self, report: &CorpusReport) -> Verdict {
        let mut v = Verdict::default();
        for f in &report.files {
            match self.files.get(&f.path) {
                Some(base) => check_file(&f.path, base, f, &mut v),
                None => v
                    .regressions
                    .push(format!("{}: not in the baseline (a new corpus file: add its rows with --update-baseline and review them)", f.path)),
            }
            crashes(f, &mut v);
        }
        for path in self.files.keys() {
            if !report.files.iter().any(|f| &f.path == path) {
                v.regressions.push(format!("{path}: in the baseline but not in the corpus (the corpus pin and the baseline are out of step)"));
            }
        }
        v
    }
}

/// A panic is never accepted, whatever the baseline says.
fn crashes(f: &FileReport, v: &mut Verdict) {
    if is_crash(&f.open_error) {
        v.regressions.push(format!("{}: CADCraft panicked opening it", f.path));
    }
    // Notes, not errors: the harness's own, from steps that do not stop a run (counting what was read,
    // comparing it), and the DWG library's for one record whose conversion panicked.
    for n in f.open_notes.iter().filter(|n| is_crash_note(n)) {
        v.regressions.push(format!("{}: CADCraft panicked ({n})", f.path));
    }
    for r in &f.routes {
        if is_crash(&r.save_error) || is_crash(&r.reopen_error) {
            v.regressions.push(format!("{} ({}): CADCraft panicked", f.path, r.route));
        }
        // A note on a kept file that could not be written is the harness's, and its path may
        // carry panic text: only the reader's notes on a reopen are looked at.
        for n in r.reopen_notes.iter().filter(|n| !n.starts_with(KEEP_FAILED_NOTE) && is_crash_note(n)) {
            v.regressions.push(format!("{} ({}): CADCraft panicked reopening it ({n})", f.path, r.route));
        }
    }
}

fn check_file(path: &str, base: &FileBaseline, f: &FileReport, v: &mut Verdict) {
    match (base.opens, f.opened()) {
        (true, false) => {
            v.regressions.push(format!("{path}: no longer opens"));
            return;
        }
        (false, true) => {
            v.improvements.push(format!("{path}: now opens"));
            return;
        }
        (false, false) => return,
        (true, true) => {}
    }
    if f.file_census.is_none() {
        // Without the count, every "read" number would be 0: an improvement against a baseline
        // that has read losses, and a pass against one that has none.
        v.regressions.push(format!("{path}: what the file holds could not be counted, so what reading leaves out is unknown"));
    } else if f.open_notes.iter().any(|n| n.contains(PANIC_MARKS[0])) {
        // The comparison panicked: `read` is empty, not better. `crashes` reports the panic.
    } else {
        diff_counts(&format!("{path} (read)"), &base.read, &totals(&f.read.totals), v);
    }
    for r in &f.routes {
        let scope = format!("{path} ({})", r.route);
        match base.routes.get(&r.route) {
            Some(b) => check_route(&scope, b, r, v),
            None => v.regressions.push(format!("{scope}: not in the baseline")),
        }
    }
    for route in base.routes.keys() {
        if !f.routes.iter().any(|r| &r.route == route) {
            v.regressions.push(format!("{path} ({route}): in the baseline but not run"));
        }
    }
}

fn check_route(scope: &str, base: &RouteBaseline, r: &RouteReport, v: &mut Verdict) {
    match (base.ok, r.ok()) {
        (true, false) => {
            v.regressions.push(format!("{scope}: no longer saves and reopens"));
            return;
        }
        (false, true) => {
            v.improvements.push(format!("{scope}: now saves and reopens"));
            // The counts of a route that did not work are not held to anything, but a type the
            // writer cannot write is not an improvement: the baseline lists it, or it is new.
            not_written(scope, base, r, v);
            return;
        }
        (false, false) => {
            // The unwritten types are known as soon as the file is saved, whether or not it
            // reopens. A run that did not save has none to compare (the baseline does not say
            // which of its own failures it was).
            if r.save_error.is_none() {
                not_written(scope, base, r, v);
            }
            return;
        }
        (true, true) => {}
    }
    not_written(scope, base, r, v);
    diff_counts(scope, &base.totals, &totals(&r.comparison.totals), v);
}

fn not_written(scope: &str, base: &RouteBaseline, r: &RouteReport, v: &mut Verdict) {
    for ty in base.not_written.keys().chain(r.not_written.keys()).collect::<BTreeSet<_>>() {
        let (b, n) = (base.not_written.get(ty).copied().unwrap_or(0), r.not_written.get(ty).copied().unwrap_or(0));
        note(scope, &format!("not written: {ty}"), b, n, v);
    }
}

fn diff_counts(scope: &str, base: &BTreeMap<Category, Counts>, now: &BTreeMap<Category, Counts>, v: &mut Verdict) {
    for cat in Category::ALL {
        // Equivalent encodings are visible in reports but are not fidelity regressions.
        if cat == Category::Representation {
            continue;
        }
        let (b, n) = (base.get(&cat).copied().unwrap_or_default(), now.get(&cat).copied().unwrap_or_default());
        for ((kind, b), n) in KINDS.iter().zip(b).zip(n) {
            note(scope, &format!("{} {kind}", cat.label()), b, n, v);
        }
    }
}

fn note(scope: &str, what: &str, base: usize, now: usize, v: &mut Verdict) {
    let line = format!("{scope}: {what} {base} → {now}");
    match now.cmp(&base) {
        std::cmp::Ordering::Greater => v.regressions.push(line),
        std::cmp::Ordering::Less => v.improvements.push(line),
        std::cmp::Ordering::Equal => {}
    }
}
