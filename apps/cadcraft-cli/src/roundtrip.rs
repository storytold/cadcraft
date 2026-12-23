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
    #[error("roundtrip: {} {why}", .path.display())]
    Unresolved { path: std::path::PathBuf, why: &'static str },
    #[error("roundtrip: the baseline would be {len} bytes, more than the {} a run reads; {} is left as it was", cadcraft_io::roundtrip::baseline::MAX_BYTES, .path.display())]
    BaselineTooBig { path: std::path::PathBuf, len: usize },
}

/// `p` made absolute, as the file system reads it. The components are taken one at a time: a name
/// that exists (links, case, short names, the `\\?\` prefix) is replaced by what it really is, so a
/// `..` after it goes to the parent of what the link points to, as the kernel does; a name that is
/// not there yet is kept as written, and a `..` after it only cancels it, as `create_dir_all` does.
/// A link that points nowhere is followed by hand, to where it points. `acc` is a real path
/// whenever it exists, so `pop` is always the parent the file system finds. `None` when the links
/// go round in a loop (the budget of hops runs out): such a path names no file, and there is no
/// folder it could be taken for. This is for a folder that is created (`--out`), and for the
/// containment check; the file a baseline is written to is `write_target`, which the file system
/// itself resolves.
pub(crate) fn resolved(p: &std::path::Path) -> Result<std::path::PathBuf, &'static str> {
    let mut hops_left = LINK_HOPS;
    resolved_through(p, &mut hops_left)
}

const LOOP: &str = "goes round in a loop of links, so it names no file";

/// Links followed by hand (the ones whose target is not there) in all, before giving up on a loop;
/// the kernel allows 40 in one lookup too. One budget is shared by the whole resolution, so a link
/// that meets itself twice cannot multiply the work.
const LINK_HOPS: u32 = 40;

fn resolved_through(p: &std::path::Path, hops_left: &mut u32) -> Result<std::path::PathBuf, &'static str> {
    use std::path::Component;
    // `absolute` is the system's own reading of the text (Windows cuts `..` and trailing dots out
    // of it, which is what the file system will do to the path it creates); on Unix it keeps `..`.
    let abs = std::path::absolute(p).unwrap_or_else(|_| std::env::current_dir().map_or_else(|_| p.to_path_buf(), |cwd| cwd.join(p)));
    let mut acc = std::path::PathBuf::new();
    for part in abs.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                acc.pop();
            }
            // The drive alone (`C:`) would mean the current folder of that drive; the root is
            // resolved, so it reads the same as the names under it.
            Component::Prefix(_) => acc.push(part),
            part => {
                acc.push(part);
                if acc.symlink_metadata().is_ok() {
                    if let Ok(real) = acc.canonicalize() {
                        acc = real;
                    } else if let Ok(target) = acc.read_link() {
                        if *hops_left == 0 {
                            return Err(LOOP);
                        }
                        *hops_left -= 1;
                        acc = resolved_through(&acc.parent().map_or(target.clone(), |dir| dir.join(&target)), hops_left)?;
                    }
                }
            }
        }
    }
    Ok(acc)
}

/// The file `--update-baseline` replaces for the name `path`: the one the file system opens for that
/// text, so the next run reads back what was written. Nothing of the text is read by hand but its
/// last name: everything before it (`..` after a link, after a name that is not there or after a
/// file, a link that goes nowhere, a name that is a file where a folder is needed) is `canonicalize`
/// of the folder as written, which is the file system's own answer and an error where it has none,
/// and must also open as a folder as written (macOS `realpath` alone lets `file/..` through).
/// The last name must be a plain name: an empty one (a trailing separator), `.` and `..` (which
/// `components` drops, so `blocker/.` would read as `blocker`) mean a folder, and on Windows so do
/// the names Win32 changes before it looks (trailing dots or spaces, device names such as `NUL`,
/// a `:` that starts a stream). A link as the last name is followed by hand (its target may be
/// missing), and its target text goes through the same rules, in the folder of the link.
fn write_target(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let mut hops_left = LINK_HOPS;
    write_target_through(path, &mut hops_left)
}

fn write_target_through(path: &std::path::Path, hops_left: &mut u32) -> std::io::Result<std::path::PathBuf> {
    use std::io::{Error, ErrorKind};
    let text = path.as_os_str().to_string_lossy();
    let last = text.rsplit(std::path::is_separator).next().unwrap_or("");
    let bare = if cfg!(windows) { last.trim_end_matches(['.', ' ']) } else { last };
    let device = cfg!(windows) && {
        let stem = bare.split('.').next().unwrap_or("").to_ascii_uppercase();
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].iter().any(|p| stem.strip_prefix(p).is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9'])))
    };
    // Win32 trims a trailing dot or space from the last part of the string it is given, so the folder
    // part (`canonicalize`d alone) and the whole name would read a part like `b ` or `b..` differently:
    // on Windows no part may end in a space or a dot, other than `.` and `..` themselves.
    let trimmed =
        cfg!(windows) && path.components().any(|c| matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().ends_with(['.', ' '])));
    let name = path.file_name().filter(|n| {
        !trimmed
            && !bare.is_empty()
            && bare != "."
            && bare != ".."
            && n.to_string_lossy() == last
            && !device
            && !(cfg!(windows) && n.to_string_lossy().contains(':'))
    });
    let Some(name) = name else {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            format!("{} does not end in a plain file name: a trailing separator, `.` or `..` names a folder", path.display()),
        ));
    };
    // macOS `realpath` does not check that a name before `.` or `..` is a folder (`blocker/..` comes
    // back as its folder); `metadata` on the text as written does, as the kernel will (#4400).
    let written = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let dir = written.canonicalize()?;
    if !dir.is_dir() || !std::fs::metadata(written).is_ok_and(|m| m.is_dir()) {
        return Err(Error::new(ErrorKind::NotADirectory, format!("{} is not a folder", written.display())));
    }
    let at = dir.join(name);
    match at.symlink_metadata() {
        // A link is taken as resolved only when its target opens as written (`blocker/.`), as above.
        Ok(m) if m.file_type().is_symlink() => match at.canonicalize().and_then(|real| at.metadata().map(|_| real)) {
            Ok(real) if real.is_dir() => {
                Err(Error::new(ErrorKind::IsADirectory, format!("{} is a link to the folder {}", at.display(), real.display())))
            }
            Ok(real) => Ok(real),
            Err(_) => {
                // Dangling, or a loop: the target text is followed by hand, in the folder of the link.
                let target = at.read_link()?;
                if *hops_left == 0 {
                    return Err(Error::new(ErrorKind::InvalidInput, format!("{} {LOOP}", path.display())));
                }
                *hops_left -= 1;
                write_target_through(&dir.join(&target), hops_left)
                    .map_err(|e| Error::new(e.kind(), format!("through the link {} to {}: {e}", at.display(), target.display())))
            }
        },
        Ok(m) if m.is_dir() => Err(Error::new(ErrorKind::IsADirectory, format!("{} is a folder", at.display()))),
        _ => Ok(at),
    }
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
        let unresolved = |path: &std::path::PathBuf| {
            let path = path.clone();
            move |why| RoundtripError::Unresolved { path, why }
        };
        let (rb, ro) = (resolved(b).map_err(unresolved(b))?, resolved(&out).map_err(unresolved(&out))?);
        if inside(&rb, &ro) {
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
    baseline_step(a, &report, &out, io)?;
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
    out: &std::path::Path,
    io: &mut Streams,
) -> std::result::Result<(), RoundtripError> {
    use cadcraft_io::roundtrip::baseline::{Baseline, MAX_BYTES};
    let Some(path) = &a.baseline else { return Ok(()) };
    if a.update_baseline {
        let text = Baseline::from_report(report).to_json();
        if !cadcraft_io::roundtrip::baseline::fits(&text) {
            return Err(RoundtripError::BaselineTooBig { path: path.clone(), len: text.len() });
        }
        // Replaced whole (a failed write leaves the old file), at the file the name opens (a baseline
        // that is a symlink stays one), and read back through the name as given.
        let write_err = |source| RoundtripError::BaselineWrite { path: path.clone(), source };
        let target = write_target(path).map_err(write_err)?;
        // The containment check ran on `resolved`, before the report was written; the file the system
        // opens must not be in the report folder either (the report folder exists now).
        if resolved(out).is_ok_and(|ro| inside(&target, &ro)) {
            return Err(RoundtripError::BaselineInReport { baseline: path.clone(), out: out.to_path_buf() });
        }
        cadcraft_io::roundtrip::corpus::replace_file(&target, text.as_bytes()).map_err(write_err)?;
        // After the write, so it cannot stop it: a name the checks above did not foresee (a short name, a
        // stream) that leads somewhere else is said, not reported as written.
        if std::fs::read(path).ok().as_deref() != Some(text.as_bytes()) {
            return Err(write_err(std::io::Error::other(format!(
                "wrote {}, but reading the name as given does not give what was written",
                target.display()
            ))));
        }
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

#[cfg(test)]
mod tests {
    use super::resolved;

    /// The root of a drive reads as `canonicalize` gives it (`\\?\D:\` on Windows), the same as the names
    /// under it, so a baseline there is found to be inside a report folder that is the root itself.
    #[test]
    fn a_root_is_resolved_like_the_names_under_it() {
        let cwd = std::env::current_dir().expect("current folder");
        let root = cwd.ancestors().last().expect("root").to_path_buf();
        assert_eq!(resolved(&root).expect("resolved"), root.canonicalize().expect("canonicalize"));
        assert!(resolved(&cwd).expect("resolved").starts_with(resolved(&root).expect("resolved")));
    }

    /// A folder to build on, empty, its own for each use.
    #[cfg(any(unix, windows))]
    fn scratch() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("cadcraft-resolved-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("create");
        d
    }

    /// A link to a folder: a symlink, or a junction on Windows (which needs no privilege).
    #[cfg(any(unix, windows))]
    fn dir_link(target: &std::path::Path, link: &std::path::Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).expect("link");
        #[cfg(windows)]
        {
            // `cmd` takes a `/` for a switch, so the paths are spelt with `\`, and it reads `&`, `^`,
            // `|`, `<` and `>` in a name unless the paths are quoted (on the raw command line). It
            // expands `%name%` even inside quotes, so a path with a `%` stops the test with a message.
            use std::os::windows::process::CommandExt;
            let spelt = |p: &std::path::Path| p.to_string_lossy().replace('/', "\\");
            let (l, t) = (spelt(link), spelt(target));
            assert!(!l.contains('%') && !t.contains('%'), "the temp folder's name has a `%`, which `cmd` would expand in `mklink`: {l}");
            let made = std::process::Command::new("cmd").raw_arg(format!("/S /C \"mklink /J \"{l}\" \"{t}\"\"")).output().expect("run mklink");
            assert!(made.status.success(), "{}{}", String::from_utf8_lossy(&made.stdout), String::from_utf8_lossy(&made.stderr));
        }
    }

    /// The file system is the judge: for each spelling, what `resolved` says before the folder is
    /// made is what `canonicalize` says after `create_dir_all` made it. The layout has a link to a
    /// folder (`l1`), a link inside it to a folder elsewhere (`real/m2`), and names that are not there.
    /// Windows takes `..` out of the text first, so there it holds the same answers to the same
    /// spellings without being the test of the links met after a `..`.
    #[cfg(any(unix, windows))]
    #[test]
    fn what_resolved_says_is_where_create_dir_all_ends_up() {
        let spellings = [
            "report",
            "missing/../report",
            "l1/report",
            "missing/../l1/report",
            "l1/m2/report",
            "l1/m2/../report",
            "missing/../l1/m2/../l2/report",
            "real/m2/../x/y",
            "l1/../report",
            "a/b/../../l1/report",
            "l1/./report",
            "l1/missing/../m2/x",
            "l1/m2/missing/../../y/z",
        ];
        for spelling in spellings {
            let s = scratch();
            std::fs::create_dir_all(s.join("real")).expect("create");
            std::fs::create_dir_all(s.join("elsewhere/sub")).expect("create");
            dir_link(&s.join("elsewhere/sub"), &s.join("real/m2"));
            dir_link(&s.join("real"), &s.join("l1"));
            let p = s.join(spelling);
            let before = resolved(&p).expect("resolved");
            std::fs::create_dir_all(&p).unwrap_or_else(|e| panic!("{spelling}: {e}"));
            let after = p.canonicalize().expect("canonicalize");
            assert_eq!(before, after, "{spelling}");
            let _ = std::fs::remove_dir_all(&s);
        }
    }

    /// The text before the last name is the file system's to read; the last name is checked here.
    #[test]
    fn write_target_takes_a_plain_name_and_refuses_a_name_that_means_a_folder() {
        let s = scratch();
        std::fs::write(s.join("file"), "x").expect("write");
        let ok = |p: std::path::PathBuf| super::write_target(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let (dir, file) = (s.canonicalize().expect("canonicalize"), s.canonicalize().expect("canonicalize").join("file"));
        assert_eq!(ok(s.join("file")), file);
        assert_eq!(ok(s.join("new.json")), dir.join("new.json"));
        assert_eq!(ok(s.join("./new.json")), dir.join("new.json"));
        let refused = ["file/", "file/.", "file/..", ".", "..", "", "new/", "new/."];
        for tail in refused {
            let p = if tail.is_empty() { std::path::PathBuf::new() } else { s.join(tail) };
            assert!(super::write_target(&p).is_err(), "{} was taken", p.display());
        }
        // A file where a folder is needed, and a folder that is not there, are the file system's errors.
        assert!(super::write_target(&s.join("file/x.json")).is_err());
        assert!(super::write_target(&s.join("missing/x.json")).is_err());
        // `..` after a file: refused on Unix, where macOS `realpath` alone reads it as the folder the
        // file is in (#4400). Windows cuts `file/..` out of the path before it opens it.
        #[cfg(unix)]
        assert!(super::write_target(&s.join("file/../x.json")).is_err());
        #[cfg(windows)]
        assert_eq!(ok(s.join("file/../x.json")), dir.join("x.json"));
        let _ = std::fs::remove_dir_all(&s);
    }

    /// Names Win32 changes before it looks are refused, since the verbatim path the write goes to
    /// would make a different file from the one the name reads.
    #[cfg(windows)]
    #[test]
    fn write_target_refuses_names_win32_changes() {
        let s = scratch();
        for name in ["base.json.", "base.json ", "NUL", "nul.json", "Com1", "lpt9.txt", "AUX.x", "ab:stream", "base.json:s", "..."] {
            assert!(super::write_target(&s.join(name)).is_err(), "{name} was taken");
        }
        // A folder part Win32 would trim, in front of a plain name.
        for dir in ["b ", "b..", "..."] {
            assert!(super::write_target(&s.join(dir).join("base.json")).is_err(), "{dir} was taken");
        }
        for name in ["com0", "COM10", "console", "nullx", "base.json"] {
            assert!(super::write_target(&s.join(name)).is_ok(), "{name} was refused");
        }
        let _ = std::fs::remove_dir_all(&s);
    }

    /// Links that go round are refused by `write_target` itself (the hops run out), not made a file.
    #[cfg(unix)]
    #[test]
    fn write_target_refuses_a_loop_of_links() {
        let s = scratch();
        std::os::unix::fs::symlink(s.join("b"), s.join("a")).expect("link");
        std::os::unix::fs::symlink(s.join("a"), s.join("b")).expect("link");
        let e = super::write_target(&s.join("a")).expect_err("a loop names no file");
        assert!(e.to_string().contains("loop of links"), "{e}");
        let _ = std::fs::remove_dir_all(&s);
    }
}
