//! `roundtrip --baseline`: a corpus run is checked against what each file may lose, add or change.

use std::path::{Path, PathBuf};

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn invoke(args: &[&str]) -> Run {
    // The files here are the test's own; no worker process is needed for DWG.
    cadcraft_io::dwg_worker::allow_in_process();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cadcraft_cli::run(args, &mut out, &mut err);
    Run { code, stdout: String::from_utf8_lossy(&out).into_owned(), stderr: String::from_utf8_lossy(&err).into_owned() }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("cc-cli-baseline-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("corpus")).expect("create scratch dir");
        Scratch(dir)
    }
    fn path(&self, rel: &str) -> String {
        self.0.join(rel).to_string_lossy().into_owned()
    }
    fn sample(&self, name: &str, to: &str) {
        let r = invoke(&["sample", name, &self.path(to)]);
        assert_eq!(r.code, 0, "{}", r.stderr);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn exists(p: &str) -> bool {
    Path::new(p).is_file()
}

/// A junction (a link to a folder that needs no privilege) made with `mklink`. `cmd` reads `&`,
/// `^`, `|`, `<` and `>` in a name unless the paths are quoted, which is done here on the raw
/// command line; it expands `%name%` even inside quotes, so a path holding a `%` is not made
/// (`false`) and the test says so and stops.
#[cfg(windows)]
fn junction(link: &str, target: &str) -> bool {
    use std::os::windows::process::CommandExt;
    let (link, target) = (link.replace('/', "\\"), target.replace('/', "\\"));
    if link.contains('%') || target.contains('%') {
        eprintln!("skipped: the temp folder's name has a `%`, which `cmd` would expand in `mklink`");
        return false;
    }
    let made = std::process::Command::new("cmd").raw_arg(format!("/S /C \"mklink /J \"{link}\" \"{target}\"\"")).output().expect("run mklink");
    assert!(made.status.success(), "{}{}", String::from_utf8_lossy(&made.stdout), String::from_utf8_lossy(&made.stderr));
    true
}

#[test]
fn a_baseline_is_written_then_checked_and_a_regression_fails() {
    let s = Scratch::new("flow");
    s.sample("bracket", "corpus/bracket.dxf");
    s.sample("floorplan", "corpus/floorplan.dxf");
    let (dir, base, out) = (s.path("corpus"), s.path("base.json"), s.path("report"));

    // Without a baseline file the run says how to make one, and fails.
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base]);
    assert_eq!(r.code, 1, "{}", r.stderr);
    assert!(r.stderr.contains("--update-baseline"), "{}", r.stderr);

    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base, "--update-baseline"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(exists(&base), "{}", r.stdout);

    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(r.stdout.contains("matches"), "{}", r.stdout);

    // A file the baseline doesn't know, and one it knows that the corpus lost, both fail.
    s.sample("bracket", "corpus/another.dxf");
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("another.dxf: not in the baseline"), "{}", r.stderr);
    std::fs::remove_file(s.path("corpus/another.dxf")).expect("remove");
    std::fs::remove_file(s.path("corpus/floorplan.dxf")).expect("remove");
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("floorplan.dxf: in the baseline but not in the corpus"), "{}", r.stderr);
}

#[test]
fn a_better_run_says_so_and_fails_only_when_exact() {
    let s = Scratch::new("better");
    s.sample("bracket", "corpus/bracket.dxf");
    let (dir, base, out) = (s.path("corpus"), s.path("base.json"), s.path("report"));
    assert_eq!(invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base, "--update-baseline"]).code, 0);
    // A baseline that allows more than the run has: 4 geometry items lost in one route.
    let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&base).expect("read baseline")).expect("baseline is JSON");
    v["files"]["bracket.dxf"]["routes"]["dxf → dxf"]["totals"]["geometry"] = serde_json::json!([4, 0, 0]);
    std::fs::write(&base, serde_json::to_string_pretty(&v).expect("serialise")).expect("write baseline");

    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(r.stdout.contains("better than the baseline: bracket.dxf (dxf → dxf): geometry lost 4 → 0"), "{}", r.stdout);
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base, "--baseline-exact"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("update the baseline"), "{}", r.stderr);
}

#[test]
fn baseline_flags_are_checked() {
    let s = Scratch::new("flags");
    s.sample("bracket", "corpus/bracket.dxf");
    let (dir, file, base) = (s.path("corpus"), s.path("corpus/bracket.dxf"), s.path("base.json"));
    // The baseline lists a whole folder: a file, a partial run and other tolerances can't match it.
    let r = invoke(&["roundtrip", &file, "--baseline", &base]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("checks a folder"), "{}", r.stderr);
    for extra in ["--same-format", "--no-census"] {
        let r = invoke(&["roundtrip", &dir, "--baseline", &base, extra]);
        assert_eq!(r.code, 2, "{extra}: {}", r.stdout);
    }
    assert_eq!(invoke(&["roundtrip", &dir, "--baseline", &base, "--tolerance", "0.1"]).code, 2);
    assert_eq!(invoke(&["roundtrip", &dir, "--update-baseline"]).code, 2, "--update-baseline needs --baseline");
    assert_eq!(invoke(&["roundtrip", &dir, "--baseline-exact"]).code, 2, "--baseline-exact needs --baseline");
    assert_eq!(invoke(&["roundtrip", &dir, "--baseline", &base, "--update-baseline", "--baseline-exact"]).code, 2);
    // A baseline that is not one is read as an error, not as an empty baseline.
    std::fs::write(&base, "{\"version\": 9, \"files\": {}}").expect("write");
    let r = invoke(&["roundtrip", &dir, "--out", &s.path("report"), "--baseline", &base]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("version 9"), "{}", r.stderr);
}

#[test]
fn a_folder_not_read_in_full_is_neither_checked_nor_written() {
    let s = Scratch::new("partial");
    s.sample("bracket", "corpus/bracket.dxf");
    let (dir, base, out) = (s.path("corpus"), s.path("base.json"), s.path("report"));
    assert_eq!(invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base, "--update-baseline"]).code, 0);
    let before = std::fs::read_to_string(&base).expect("read baseline");
    // Folders past the harness's depth limit are left out: what is in them is not in the report.
    let deep = (0..40).fold(PathBuf::from(&dir), |p, _| p.join("d"));
    std::fs::create_dir_all(&deep).expect("create deep folders");

    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("not read completely"), "{}", r.stderr);
    assert!(!r.stdout.contains("matches"), "{}", r.stdout);
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base, "--update-baseline"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("not read completely"), "{}", r.stderr);
    assert_eq!(std::fs::read_to_string(&base).expect("read baseline"), before, "the baseline was rewritten");
    // The report is still written.
    assert!(exists(&s.path("report/report.json")));
}

#[test]
fn a_baseline_inside_the_report_folder_is_refused_before_anything_is_written() {
    let s = Scratch::new("inside");
    s.sample("bracket", "corpus/bracket.dxf");
    let (dir, out) = (s.path("corpus"), s.path("report"));
    std::fs::create_dir_all(&out).expect("create report folder");
    let base = s.path("report/report.json");
    std::fs::write(&base, "kept").expect("write");
    for extra in [&[][..], &["--update-baseline"][..]] {
        let mut args = vec!["roundtrip", &dir, "--out", &out, "--baseline", &base];
        args.extend_from_slice(extra);
        let r = invoke(&args);
        assert_eq!(r.code, 1, "{}", r.stdout);
        assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
        assert_eq!(std::fs::read_to_string(&base).expect("read"), "kept");
        assert!(!exists(&s.path("report/report.md")), "the report was written before the refusal");
    }
    // The default report folder is inside the corpus folder: a baseline there is refused too.
    let r = invoke(&["roundtrip", &dir, "--baseline", &s.path("corpus/report/base.json"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
    assert!(!Path::new(&s.path("corpus/report")).exists(), "the default report folder was created before the refusal");
    // A `..` and a different case in a folder that does not exist yet are looked through.
    let r = invoke(&["roundtrip", &dir, "--baseline", &s.path("corpus/other/../report/base.json"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
    if cfg!(any(windows, target_os = "macos")) {
        let r = invoke(&["roundtrip", &dir, "--out", &s.path("Fresh"), "--baseline", &s.path("fresh/base.json"), "--update-baseline"]);
        assert_eq!(r.code, 1, "{}", r.stdout);
    }
}

/// `..` after a link is read the way the file system reads it, which is not the text of the path:
/// `link/../report` is a folder next to `real/sub`, not next to `link`. Windows cuts `..` out of
/// the text before the file system sees it, so this case is Unix only.
#[cfg(unix)]
#[test]
fn a_baseline_reached_through_a_link_and_dot_dot_is_still_inside_the_report_folder() {
    let s = Scratch::new("link");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("real/sub")).expect("create");
    std::os::unix::fs::symlink(s.path("real/sub"), s.path("link")).expect("link");
    let dir = s.path("corpus");
    let (out, base) = (s.path("real/report"), s.path("link/../report/report.json"));
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base, "--update-baseline"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
    assert!(!exists(&s.path("real/report/report.json")), "the report was written before the refusal");
    // A baseline next to the link, outside the report folder, is fine.
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &s.path("link/../base.json"), "--update-baseline"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(exists(&s.path("real/base.json")));
}

/// A name that is not there, cancelled by `..`, does not hide the link after it: `--out
/// missing/../link/report` writes into what `link` points to, where the baseline is.
#[cfg(unix)]
#[test]
fn a_link_met_after_a_missing_name_is_cancelled_is_still_resolved() {
    let s = Scratch::new("missing_link");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("real/report")).expect("create");
    std::os::unix::fs::symlink(s.path("real"), s.path("link")).expect("link");
    let baseline = s.path("real/report/report.json");
    std::fs::write(&baseline, "keep").expect("write");
    let dir = s.path("corpus");
    let out = s.path("missing/../link/report");
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &baseline]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
    assert_eq!(std::fs::read_to_string(&baseline).expect("read"), "keep", "the baseline was overwritten");
    assert!(!Path::new(&s.path("missing")).exists(), "a folder was created before the refusal");
    assert!(!exists(&s.path("real/report/report.md")), "a report was written before the refusal");
}

/// A junction (a link that needs no privilege on Windows) in front of the report folder is
/// resolved too.
#[cfg(windows)]
#[test]
fn a_baseline_reached_through_a_junction_is_still_inside_the_report_folder() {
    let s = Scratch::new("junction");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("real")).expect("create");
    if !junction(&s.path("link"), &s.path("real")) {
        return;
    }
    let dir = s.path("corpus");
    let (out, base) = (s.path("real/report"), s.path("link/report/report.json"));
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base, "--update-baseline"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
}

/// A link met after the first cancelled name is followed too: in `missing/../l1/m2/../l2/report`
/// `l1` points to `real` and `real/m2` to a folder elsewhere, so `m2/..` is that folder's parent
/// and the report goes there, where the baseline is.
#[cfg(unix)]
#[test]
fn a_link_met_after_two_cancelled_names_is_still_resolved() {
    let s = Scratch::new("two_cancels");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("real")).expect("create");
    std::fs::create_dir_all(s.path("elsewhere/sub")).expect("create");
    std::fs::create_dir_all(s.path("elsewhere/l2/report")).expect("create");
    std::os::unix::fs::symlink(s.path("real"), s.path("l1")).expect("link");
    std::os::unix::fs::symlink(s.path("elsewhere/sub"), s.path("real/m2")).expect("link");
    let baseline = s.path("elsewhere/l2/report/report.json");
    std::fs::write(&baseline, "keep").expect("write");
    let dir = s.path("corpus");
    let out = s.path("missing/../l1/m2/../l2/report");
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &baseline]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
    assert_eq!(std::fs::read_to_string(&baseline).expect("read"), "keep", "the baseline was overwritten");
    assert!(!Path::new(&s.path("missing")).exists(), "a folder was created before the refusal");
    assert!(!exists(&s.path("elsewhere/l2/report/report.md")), "a report was written before the refusal");
}

/// A link that points nowhere (yet) is followed to where it points: the report folder is created
/// there, so a baseline reached through the link is inside it.
#[cfg(unix)]
#[test]
fn a_link_that_points_nowhere_is_followed_to_where_it_points() {
    let s = Scratch::new("dangling");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("real")).expect("create");
    std::os::unix::fs::symlink(s.path("real/report"), s.path("bl")).expect("link");
    let dir = s.path("corpus");
    let r = invoke(&["roundtrip", &dir, "--out", &s.path("real/report"), "--baseline", &s.path("bl/report.json"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
    assert!(!Path::new(&s.path("real/report")).exists(), "the report folder was created before the refusal");
}

/// The same spelling as the Unix test of a link after a cancelled missing name. Windows cuts the
/// `..` out of the text first, so this is a guard, not a test of the loop in `resolved`.
#[cfg(windows)]
#[test]
fn a_junction_met_after_a_missing_name_is_cancelled_is_still_resolved() {
    let s = Scratch::new("missing_junction");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("real/report")).expect("create");
    if !junction(&s.path("link"), &s.path("real")) {
        return;
    }
    let baseline = s.path("real/report/report.json");
    std::fs::write(&baseline, "keep").expect("write");
    let dir = s.path("corpus");
    let out = s.path("missing/../link/report");
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &baseline]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(r.stderr.contains("inside the report folder"), "{}", r.stderr);
    assert_eq!(std::fs::read_to_string(&baseline).expect("read"), "keep");
}

/// What each kind of link at an output name must not do: the run replaces the name and leaves
/// the baseline the link pointed at as it was.
fn output_linked_to_the_baseline(tag: &str, link: impl Fn(&Path, &Path)) {
    let s = Scratch::new(tag);
    s.sample("bracket", "corpus/bracket.dxf");
    let (dir, base) = (s.path("corpus"), s.path("base.json"));
    let r = invoke(&["roundtrip", &dir, "--out", &s.path("first"), "--baseline", &base, "--update-baseline"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let before = std::fs::read(&base).expect("read");
    let out = s.path("report");
    std::fs::create_dir_all(&out).expect("create");
    for name in ["report.json", "report.md"] {
        link(Path::new(&base), &Path::new(&out).join(name));
    }
    let r = invoke(&["roundtrip", &dir, "--out", &out, "--baseline", &base]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert_eq!(std::fs::read(&base).expect("read"), before, "the baseline was written through a link");
    let report = std::fs::read_to_string(Path::new(&out).join("report.json")).expect("read");
    assert_ne!(report.as_bytes(), &before[..], "the report was not written");
    assert!(std::fs::read_to_string(Path::new(&out).join("report.md")).expect("read").starts_with('#'));
}

#[test]
fn a_report_that_is_a_hard_link_to_the_baseline_does_not_write_the_baseline() {
    output_linked_to_the_baseline("outlink_hard", |base, name| std::fs::hard_link(base, name).expect("hard link"));
}

#[cfg(unix)]
#[test]
fn a_report_that_is_a_symlink_to_the_baseline_does_not_write_the_baseline() {
    output_linked_to_the_baseline("outlink_sym", |base, name| std::os::unix::fs::symlink(base, name).expect("symlink"));
}

/// An update replaces the file whole: the new content is complete and no temp file is left.
#[test]
fn an_updated_baseline_is_whole_and_leaves_no_temp_file() {
    let s = Scratch::new("update_whole");
    s.sample("bracket", "corpus/bracket.dxf");
    let (dir, base) = (s.path("corpus"), s.path("base.json"));
    std::fs::write(&base, "old").expect("write");
    let r = invoke(&["roundtrip", &dir, "--out", &s.path("report"), "--baseline", &base, "--update-baseline"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let text = std::fs::read_to_string(&base).expect("read");
    assert!(text.starts_with('{') && text.trim_end().ends_with('}'), "not a whole baseline: {text:?}");
    let r = invoke(&["roundtrip", &dir, "--out", &s.path("report2"), "--baseline", &base]);
    assert_eq!(r.code, 0, "the written baseline does not read back: {}{}", r.stdout, r.stderr);
    let left: Vec<_> = std::fs::read_dir(&s.0).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    assert!(left.iter().all(|n| !n.ends_with(".tmp")), "{left:?}");
}

/// A baseline that is a link stays a link: the file it points at is the one replaced.
#[cfg(unix)]
#[test]
fn an_updated_baseline_that_is_a_symlink_is_still_a_symlink() {
    let s = Scratch::new("update_link");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("elsewhere")).expect("create");
    std::fs::write(s.path("elsewhere/base.json"), "old").expect("write");
    std::os::unix::fs::symlink(s.path("elsewhere/base.json"), s.path("base.json")).expect("symlink");
    let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &s.path("base.json"), "--update-baseline"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(std::fs::symlink_metadata(s.path("base.json")).expect("meta").file_type().is_symlink(), "the link was replaced");
    assert_ne!(std::fs::read_to_string(s.path("elsewhere/base.json")).expect("read"), "old");
    let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report2"), "--baseline", &s.path("base.json")]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
}

/// Links that go round (`a -> b -> a`) name no file: the update says so, and the link is not
/// replaced by a regular file, as it was when the hops ran out.
#[cfg(unix)]
#[test]
fn a_baseline_that_is_a_loop_of_links_is_refused_and_left_a_link() {
    let s = Scratch::new("loop");
    s.sample("bracket", "corpus/bracket.dxf");
    std::os::unix::fs::symlink(s.path("b"), s.path("a")).expect("symlink");
    std::os::unix::fs::symlink(s.path("a"), s.path("b")).expect("symlink");
    let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &s.path("a"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("loop of links"), "{}", r.stderr);
    assert!(std::fs::symlink_metadata(s.path("a")).expect("meta").file_type().is_symlink(), "the link was replaced");
}

/// The same loop in front of the report folder is refused before anything is written.
#[cfg(unix)]
#[test]
fn a_report_folder_that_is_a_loop_of_links_is_refused() {
    let s = Scratch::new("loop_out");
    s.sample("bracket", "corpus/bracket.dxf");
    std::os::unix::fs::symlink(s.path("b"), s.path("a")).expect("symlink");
    std::os::unix::fs::symlink(s.path("a"), s.path("b")).expect("symlink");
    let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("a/report"), "--baseline", &s.path("base.json"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("loop of links"), "{}", r.stderr);
    assert!(!exists(&s.path("base.json")));
}

/// `missing/../base.json` is not found by the next run, so it is not written either: the folder
/// the name is in must exist as written. A new file name in a folder that exists still works.
#[cfg(unix)]
#[test]
fn a_baseline_in_a_folder_that_is_not_there_as_written_is_not_written() {
    let s = Scratch::new("missing_parent");
    s.sample("bracket", "corpus/bracket.dxf");
    let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &s.path("missing/../base.json"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("can't write the baseline"), "{}", r.stderr);
    assert!(!exists(&s.path("base.json")), "a baseline was written at the cancelled spelling");
    assert!(!Path::new(&s.path("missing")).exists());
    let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &s.path("new.json"), "--update-baseline"]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert!(exists(&s.path("new.json")));
}

/// The `missing/..` can also be in what a link points at: `s/base.json -> missing/../real.json`
/// is written where the next run cannot read it, so it is refused too.
#[cfg(unix)]
#[test]
fn a_baseline_link_that_points_through_a_missing_name_is_not_written() {
    let s = Scratch::new("missing_in_link");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("s")).expect("create");
    std::os::unix::fs::symlink("missing/../real.json", s.path("s/base.json")).expect("symlink");
    let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &s.path("s/base.json"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("can't write the baseline"), "{}", r.stderr);
    assert!(!exists(&s.path("s/real.json")), "the baseline was written at the cancelled spelling");
}

/// `..` after something that is not a folder is not cancelled either: `base.json -> blocker/../real.json`
/// with `blocker` a file is read as `blocker/..`, which the file system refuses (NotADirectory).
#[cfg(unix)]
#[test]
fn a_baseline_link_that_goes_dot_dot_after_a_file_is_not_written() {
    let s = Scratch::new("dot_dot_file");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::write(s.path("blocker"), "file").expect("write");
    std::os::unix::fs::symlink("blocker/../real.json", s.path("base.json")).expect("symlink");
    let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &s.path("base.json"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(r.stderr.contains("can't write the baseline"), "{}", r.stderr);
    assert!(!exists(&s.path("real.json")), "the baseline was written at the cancelled spelling");
    assert_eq!(std::fs::read_to_string(s.path("blocker")).expect("read"), "file");
    // The same typed, not as a link.
    let r =
        invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &s.path("blocker/../typed.json"), "--update-baseline"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(!exists(&s.path("typed.json")));
}

/// A name that ends in `.`, `..` or a separator names a folder, which `components` hides (`blocker/.`
/// reads as `blocker`): typed or in a link, it is refused and nothing is replaced.
#[cfg(unix)]
#[test]
fn a_baseline_that_names_a_folder_by_its_last_part_is_not_written() {
    let s = Scratch::new("folder_names");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::write(s.path("blocker"), "file").expect("write");
    std::fs::create_dir_all(s.path("dir")).expect("create");
    // (name, what follows it): the same text is typed, and is the target of a link.
    let ends =
        [("blocker", "/."), ("blocker", "/"), ("dir", "/."), ("dir", "/"), ("dir", "/.."), ("missing", "/"), ("missing", "/."), ("dir", "/../dir/.")];
    for (name, tail) in ends {
        let typed = s.path(name) + tail;
        let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &typed, "--update-baseline"]);
        assert_eq!(r.code, 1, "{typed}: {}{}", r.stdout, r.stderr);
        assert!(r.stderr.contains("can't write the baseline"), "{typed}: {}", r.stderr);
        let link = s.path("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&typed, &link).expect("symlink");
        let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &link, "--update-baseline"]);
        assert_eq!(r.code, 1, "link to {typed}: {}{}", r.stdout, r.stderr);
        assert!(r.stderr.contains("can't write the baseline"), "link to {typed}: {}", r.stderr);
        assert!(std::fs::symlink_metadata(&link).expect("meta").file_type().is_symlink(), "link to {typed}: the link was replaced");
        assert_eq!(std::fs::read_to_string(s.path("blocker")).expect("read"), "file", "{typed}: the file was replaced");
        assert!(Path::new(&s.path("dir")).is_dir(), "{typed}: the folder was replaced");
        assert!(!Path::new(&s.path("missing")).exists(), "{typed}: something was made at the name");
    }
}

/// A folder where the file is, typed (with a separator, or `.`, after it or not) or through a link,
/// is refused, not renamed over; a name with a trailing separator that is not there makes nothing.
#[test]
fn a_baseline_that_is_a_folder_or_a_link_to_one_is_not_written() {
    let s = Scratch::new("folder_baseline");
    s.sample("bracket", "corpus/bracket.dxf");
    std::fs::create_dir_all(s.path("dir")).expect("create");
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut names = vec![s.path("dir"), s.path("dir/"), s.path("dir/."), s.path("dir/../dir"), s.path("missing/")];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(s.path("dir"), s.path("link")).expect("symlink");
        names.push(s.path("link"));
    }
    for name in names {
        let r = invoke(&["roundtrip", &s.path("corpus"), "--out", &s.path("report"), "--baseline", &name, "--update-baseline"]);
        assert_eq!(r.code, 1, "{name}: {}{}", r.stdout, r.stderr);
        assert!(r.stderr.contains("can't write the baseline"), "{name}: {}", r.stderr);
        assert!(Path::new(&s.path("dir")).is_dir(), "{name}: the folder was replaced");
        assert!(!Path::new(&s.path("missing")).exists(), "{name}: something was made at the name");
    }
    #[cfg(unix)]
    assert!(std::fs::symlink_metadata(s.path("link")).expect("meta").file_type().is_symlink());
}
