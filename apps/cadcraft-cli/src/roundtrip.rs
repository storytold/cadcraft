//! `roundtrip`: the corpus harness of `cadcraft_io::roundtrip::corpus` over a file or folder.

use super::args::RoundtripArgs;
use super::error::{CliError, Result};
use super::output::Streams;

/// Why `roundtrip` stopped.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RoundtripError {
    #[error("roundtrip: give a FILE or FOLDER, or set CADCRAFT_CORPUS_DIR")]
    NoPath,
    #[error("roundtrip: no such file or folder: {}", .0.display())]
    Missing(std::path::PathBuf),
    #[error("roundtrip: no DXF or DWG files in {}", .0.display())]
    Empty(std::path::PathBuf),
    #[error("roundtrip: can't write the report to {}: {source}", .path.display())]
    Report { path: std::path::PathBuf, source: std::io::Error },
    #[error("roundtrip: {} strict failures:\n{}", .0.len(), .0.join("\n"))]
    Strict(Vec<String>),
    #[error("roundtrip: --baseline checks a folder of drawings, not one file")]
    BaselineNeedsFolder,
    #[error("roundtrip: can't read the baseline {}: {why}", .path.display())]
    BaselineRead { path: std::path::PathBuf, why: String },
    #[error("roundtrip: can't write the baseline {}: {source}", .path.display())]
    BaselineWrite { path: std::path::PathBuf, source: std::io::Error },
    #[error("roundtrip: {} differences from the baseline:\n{}", .0.len(), .0.join("\n"))]
    Baseline(Vec<String>),
    #[error("roundtrip: the baseline {} is inside the report folder {}, which the run rewrites", .baseline.display(), .out.display())]
    BaselineInReport { baseline: std::path::PathBuf, out: std::path::PathBuf },
    #[error("roundtrip: the folder was not read completely, so it is neither checked against nor written as a baseline:\n{}", .0.join("\n"))]
    BaselineIncomplete(Vec<String>),
    #[error("roundtrip: the baseline would be {len} bytes, more than the {} a run reads; {} is left as it was", cadcraft_io::roundtrip::baseline::MAX_BYTES, .path.display())]
    BaselineTooBig { path: std::path::PathBuf, len: usize },
}

/// `p` made absolute, as the file system reads it: the longest part that exists is resolved first
/// (links, `..` after a link, case, short names, the `\\?\` prefix), and what is left, which does
/// not exist yet, is appended, where a `..` only cancels a name that is not there. Once such a
/// name is cancelled, what follows it is read again (`missing/../link/x` is `x` in what `link`
/// points to), until the path no longer changes.
fn resolved(p: &std::path::Path) -> std::path::PathBuf {
    // `absolute` is the system's own reading of the text (Windows cuts `..` and trailing dots out
    // of it, which is what the file system will do to the path it creates); on Unix it keeps `..`.
    let mut cur = std::path::absolute(p).unwrap_or_else(|_| std::env::current_dir().map_or_else(|_| p.to_path_buf(), |cwd| cwd.join(p)));
    // A pass that finds no `..` left gives back what it was given, so this settles; the count is a bound.
    for _ in 0..cur.components().count() + 2 {
        let next = resolved_once(&cur);
        if next == cur {
            break;
        }
        cur = next;
    }
    cur
}

/// One reading of `abs`: its longest existing part resolved, the rest appended.
fn resolved_once(abs: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let parts: Vec<Component> = abs.components().collect();
    for n in (1..=parts.len()).rev() {
        let head: std::path::PathBuf = parts[..n].iter().collect();
        if let Ok(real) = head.canonicalize() {
            return parts[n..].iter().fold(real, |mut acc, part| {
                match part {
                    Component::ParentDir => {
                        acc.pop();
                    }
                    Component::CurDir => {}
                    part => acc.push(part),
                }
                acc
            });
        }
    }
    abs.to_path_buf()
}

/// Whether `path` is `dir` or in it; names differing only in case are the same on Windows and macOS.
fn inside(path: &std::path::Path, dir: &std::path::Path) -> bool {
    if !cfg!(any(windows, target_os = "macos")) {
        return path.starts_with(dir);
    }
    let fold = |p: &std::path::Path| -> Vec<String> { p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect() };
    fold(path).starts_with(&fold(dir))
}

/// What the walk couldn't look at, so the report isn't taken for the whole corpus: said on
/// stderr, and failures of a strict run.
fn left_out(w: &cadcraft_io::roundtrip::corpus::Walk) -> Vec<String> {
    let mut out: Vec<String> = w.unreadable.iter().map(|u| format!("not read: {u}")).collect();
    if w.truncated {
        out.push("left out: files or folders past the harness limits".to_string());
    }
    out
}

pub(crate) fn roundtrip(a: &RoundtripArgs, io: &mut Streams) -> Result {
    use cadcraft_io::roundtrip::corpus;
    let path = a.path.clone().or_else(|| std::env::var_os("CADCRAFT_CORPUS_DIR").map(Into::into)).ok_or(RoundtripError::NoPath)?;
    if a.baseline.is_some() && !path.is_dir() {
        return Err(RoundtripError::BaselineNeedsFolder.into());
    }
    let mut missed = Vec::new();
    let (root, files, out) = if path.is_dir() {
        let out = a.out.clone().unwrap_or_else(|| path.join("report"));
        // The report folder, and the saved copies in it, are never read back as corpus files.
        let walk = corpus::walk(&path, &[out.clone(), out.join("saved")]);
        missed = left_out(&walk);
        for m in &missed {
            io.errln(format_args!("roundtrip: {m}"));
        }
        (path, walk.files, out)
    } else if path.is_file() {
        let root = path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
        let out = a.out.clone().unwrap_or_else(|| root.join("report"));
        (root, vec![path], out)
    } else {
        return Err(RoundtripError::Missing(path).into());
    };
    if files.is_empty() {
        // A folder it couldn't read isn't an empty one.
        return Err(if missed.is_empty() { RoundtripError::Empty(root) } else { RoundtripError::Strict(missed) }.into());
    }
    if let Some(b) = &a.baseline {
        // The report folder is rewritten before the baseline is read or written.
        if inside(&resolved(b), &resolved(&out)) {
            return Err(RoundtripError::BaselineInReport { baseline: b.clone(), out }.into());
        }
    }
    let mut opts = corpus::CorpusOptions { cross_format: !a.same_format, census: !a.no_census, ..Default::default() };
    opts.compare.abs_tol = a.tolerance;
    if a.keep_saved {
        opts.keep_saved = Some(out.join("saved"));
    }
    let report = corpus::run(&root, &files, &opts, &mut |i, n, rel| io.errln(format_args!("[{}/{n}] {rel}", i + 1)));
    for f in &report.files {
        let routes: Vec<String> = f
            .routes
            .iter()
            .map(|r| match (&r.save_error, &r.reopen_error) {
                (Some(_), _) => format!("{}: save failed", r.route),
                (None, Some(_)) => format!("{}: reopen failed", r.route),
                (None, None) => {
                    let t = r.comparison.total();
                    format!("{}: {} lost, {} added, {} changed", r.route, t.lost, t.added, t.changed)
                }
            })
            .collect();
        match &f.open_error {
            Some(e) => io.outln(format_args!("{}: open failed: {e}", f.path)),
            None => io.outln(format_args!("{}: opened; {}", f.path, routes.join("; "))),
        }
    }
    let (md, json) = report.write(&out).map_err(|source| RoundtripError::Report { path: out.clone(), source })?;
    io.outln(format_args!("report: {}", md.display()));
    io.outln(format_args!("        {}", json.display()));
    if a.baseline.is_some() && !missed.is_empty() {
        // A folder the walk could not read in full is not the corpus the baseline lists.
        return Err(RoundtripError::BaselineIncomplete(missed).into());
    }
    baseline_step(a, &report, io)?;
    // CADCRAFT_CORPUS_STRICT=1: a file that doesn't open, save or reopen, or records a writer
    // leaves out, fail the run (the report is written first).
    if std::env::var("CADCRAFT_CORPUS_STRICT").is_ok_and(|v| v == "1") {
        let mut failed = report.strict_failures();
        failed.extend(missed);
        if !failed.is_empty() {
            return Err(CliError::from(RoundtripError::Strict(failed)));
        }
    }
    Ok(())
}

/// `--baseline FILE`: write the baseline from this run (`--update-baseline`), or compare the run
/// with it. A regression fails; an improvement is said, and fails only with `--baseline-exact`.
fn baseline_step(
    a: &RoundtripArgs,
    report: &cadcraft_io::roundtrip::corpus::CorpusReport,
    io: &mut Streams,
) -> std::result::Result<(), RoundtripError> {
    use cadcraft_io::roundtrip::baseline::{Baseline, MAX_BYTES};
    let Some(path) = &a.baseline else { return Ok(()) };
    if a.update_baseline {
        let text = Baseline::from_report(report).to_json();
        if !cadcraft_io::roundtrip::baseline::fits(&text) {
            return Err(RoundtripError::BaselineTooBig { path: path.clone(), len: text.len() });
        }
        std::fs::write(path, text).map_err(|source| RoundtripError::BaselineWrite { path: path.clone(), source })?;
        io.outln(format_args!("baseline: wrote {}", path.display()));
        return Ok(());
    }
    let read_err = |why: String| RoundtripError::BaselineRead { path: path.clone(), why };
    let len = std::fs::metadata(path).map_err(|e| read_err(format!("{e} (write it with --update-baseline)")))?.len();
    if len > MAX_BYTES {
        return Err(read_err(format!("the file is {len} bytes, more than the {MAX_BYTES} read")));
    }
    let text = std::fs::read_to_string(path).map_err(|e| read_err(e.to_string()))?;
    let verdict = Baseline::from_json(&text).map_err(read_err)?.check(report);
    for line in &verdict.improvements {
        io.outln(format_args!("baseline: better than the baseline: {line}"));
    }
    if !verdict.improvements.is_empty() {
        io.outln(format_args!("baseline: lower it with --update-baseline and commit the new baseline"));
    }
    let mut failed = verdict.regressions;
    if a.baseline_exact {
        failed.extend(verdict.improvements.into_iter().map(|l| format!("{l} (better: update the baseline)")));
    }
    if failed.is_empty() {
        io.outln(format_args!("baseline: {} matches", path.display()));
        Ok(())
    } else {
        Err(RoundtripError::Baseline(failed))
    }
}
