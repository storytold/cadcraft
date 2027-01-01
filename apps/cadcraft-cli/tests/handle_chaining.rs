//! A `--cmd` can act on a handle an earlier `--cmd` in the same run returned (#1663).
//!
//! `mview` answers `{"viewports":["100"]}`, but a following `viewport.set` could not use that
//! handle: it had to be guessed, selected by point, or activated with `mspace`. A `--cmd` parameter
//! value of exactly `{last}` is now filled in with the last handle an earlier `--cmd` returned.

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cadcraft-cli"))
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("run cadcraft-cli")
}

/// The issue's sequence: `viewport.set` straight after `mview`, addressing the new viewport by the
/// handle the runner remembers.
#[test]
fn viewport_set_after_mview_uses_the_returned_handle() {
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"layout.set {"name":"Layout1"}"#,
        "--cmd",
        r#"mview {"p1":[20,20],"p2":[200,150]}"#,
        "--cmd",
        r#"viewport.set {"handle":"{last}","scale":1}"#,
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "exit {:?}\nstdout: {stdout}\nstderr: {stderr}", out.status);
    let mview = stdout.lines().find(|l| l.contains("\"viewports\"")).unwrap_or_else(|| panic!("no mview result in {stdout:?}"));
    let created: serde_json::Value = serde_json::from_str(mview).expect("mview result is JSON");
    let handle = created["viewports"].as_array().and_then(|a| a.first()).and_then(|h| h.as_str()).expect("a viewport handle");
    assert!(handle.eq_ignore_ascii_case("100"), "{mview}");
    let set = stdout.lines().find(|l| l.contains("\"viewHeight\"")).unwrap_or_else(|| panic!("no viewport.set result in {stdout:?}"));
    let vp: serde_json::Value = serde_json::from_str(set).expect("viewport.set result is JSON");
    assert_eq!(vp[0]["handle"].as_str(), Some(handle), "viewport.set changed the viewport `{handle}`: {set}");
    assert_eq!(vp[0]["scale"].as_f64(), Some(1.0), "{set}");
}

/// A `--commands` file's entries share the same `{last}` handle chain as `--cmd` steps.
#[test]
fn commands_file_entries_keep_last_handle_chaining() {
    let dir = std::env::temp_dir().join(format!("cadcraft-cli-commands-last-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("cmds.json");
    let commands = serde_json::json!([
        {"command": "layout.set", "params": {"name": "Layout1"}},
        {"command": "mview", "params": {"p1": [20, 20], "p2": [200, 150]}},
        {"command": "viewport.set", "params": {"handle": "{last}", "scale": 1}}
    ]);
    std::fs::write(&path, serde_json::to_string_pretty(&commands).unwrap()).unwrap();
    let out = run(&["run", "--metric", "--commands", path.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "exit {:?}\nstdout: {stdout}\nstderr: {stderr}", out.status);
    let mview = stdout.lines().find(|l| l.contains("\"viewports\"")).unwrap_or_else(|| panic!("no mview result in {stdout:?}"));
    let created: serde_json::Value = serde_json::from_str(mview).expect("mview result is JSON");
    let handle = created["viewports"].as_array().and_then(|a| a.first()).and_then(|h| h.as_str()).expect("a viewport handle");
    assert!(handle.eq_ignore_ascii_case("100"), "{mview}");
    let set = stdout.lines().find(|l| l.contains("\"viewHeight\"")).unwrap_or_else(|| panic!("no viewport.set result in {stdout:?}"));
    let vp: serde_json::Value = serde_json::from_str(set).expect("viewport.set result is JSON");
    assert_eq!(vp[0]["handle"].as_str(), Some(handle), "viewport.set changed the viewport `{handle}`: {set}");
    assert_eq!(vp[0]["scale"].as_f64(), Some(1.0), "{set}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `{last}` with no handle to fill in is a clear error, not the token reaching the command.
#[test]
fn last_without_an_earlier_handle_is_an_error() {
    let out = run(&["run", "--metric", "--cmd", r#"viewport.set {"handle":"{last}","scale":1}"#]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stdout: {:?}\nstderr: {stderr}", String::from_utf8_lossy(&out.stdout));
    assert!(stderr.contains("{last}"), "the error names the placeholder: {stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

/// The last JSON value a run printed: command results are one JSON value a line (`null` is not
/// printed).
fn last_json(stdout: &str) -> serde_json::Value {
    let line = stdout
        .lines()
        .rev()
        .find(|l| {
            let t = l.trim_start();
            t.starts_with('{') || t.starts_with('[')
        })
        .unwrap_or_else(|| panic!("no JSON result in {stdout:?}"));
    serde_json::from_str(line).expect("command result is JSON")
}

/// `{last}` was not replaced: the error names the placeholder, and the run fails cleanly.
fn assert_needs_an_earlier_handle(out: &Output) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stdout: {:?}\nstderr: {stderr}", String::from_utf8_lossy(&out.stdout));
    assert!(stderr.contains("{last}"), "the error names the placeholder: {stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

/// A user-defined name that happens to look like a handle is not a returned handle. `group`
/// answers `{"name":"100","members":1}`: `100` is the first line's handle, but the name is not an
/// object reference and must not replace the last handle the `line` command returned (`101`).
#[test]
fn a_group_name_that_looks_like_a_handle_is_not_last() {
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"line {"points":[[0,0],[10,0]]}"#,
        "--cmd",
        r#"line {"points":[[0,10],[10,10]]}"#,
        "--cmd",
        r#"group {"name":"100","handles":["101"]}"#,
        "--cmd",
        r#"erase {"handles":["{last}"]}"#,
        "--cmd",
        r#"entities {"type":"LINE"}"#,
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "exit {:?}\nstdout: {stdout}\nstderr: {stderr}", out.status);
    let r = last_json(&stdout);
    assert_eq!(r["count"].as_u64(), Some(1), "one line is left: {stdout}");
    let left: Vec<&str> = r["entities"].as_array().into_iter().flatten().filter_map(|e| e["handle"].as_str()).collect();
    assert_eq!(left, ["100"], "the group name 100 did not replace the handle 101 the line command returned: {stdout}");
}

/// The references ATTIN reports for a tag it ignored are a diagnosis, not what the command returned
/// to act on: `{last}` stays the line drawn before it (#4751).
#[test]
fn references_attin_reports_are_not_last() {
    let run_steps = |steps: &[&str]| {
        let mut args = vec!["run", "--metric"];
        for &step in steps {
            args.extend(["--cmd", step]);
        }
        let out = run(&args);
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "exit {:?}\nstdout: {stdout}\nstderr: {}", out.status, String::from_utf8_lossy(&out.stderr));
        stdout
    };
    let setup = [
        r#"attdef {"tag":"FIXED","default":"A","constant":true,"at":[0,0],"height":1}"#,
        r#"block {"name":"B","base":[0,0],"handles":["{last}"],"keep":"delete"}"#,
        r#"insert {"name":"B","at":[5,5]}"#,
    ];
    // The same steps give the same handle in the runs below.
    let inserted = last_json(&run_steps(&setup));
    let reference = inserted["handle"].as_str().expect("INSERT returns its handle");
    for (tag, key) in [("NOPE", "unknownTags"), ("FIXED", "constantTags")] {
        let attin = format!("attin {}", serde_json::json!({"text": format!("Handle\t{tag}\r\n{reference}\tother\r\n")}));
        let line = r#"line {"points":[[0,0],[10,0]]}"#;
        let stdout = run_steps(&[setup[0], setup[1], setup[2], line, &attin, r#"erase {"handles":["{last}"]}"#, "entities {}"]);
        let report = stdout.lines().find(|l| l.contains(key)).unwrap_or_else(|| panic!("no {key} in {stdout:?}"));
        assert!(report.contains(reference), "ATTIN names the reference: {report}");
        let r = last_json(&stdout);
        let left: Vec<&str> = r["entities"].as_array().into_iter().flatten().filter_map(|e| e["handle"].as_str()).collect();
        assert_eq!(left, [reference], "{key}: the line was erased, not the block reference: {stdout}");
    }
}

/// `new` makes another drawing current: the handle an earlier `--cmd` returned in the old drawing
/// is not a handle of the new one.
#[test]
fn last_is_cleared_when_new_switches_drawings() {
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"line {"points":[[0,0],[10,0]]}"#,
        "--cmd",
        r#"new {"metric":true}"#,
        "--cmd",
        r#"erase {"handles":["{last}"]}"#,
    ]);
    assert_needs_an_earlier_handle(&out);
}

/// `open` makes the opened file the current drawing: a handle from the drawing before it is stale.
#[test]
fn last_is_cleared_when_open_switches_drawings() {
    let dir = std::env::temp_dir().join(format!("cc-cli-last-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let dxf = dir.join("opened.dxf");
    let sample = run(&["sample", "bracket", dxf.to_str().expect("temp path")]);
    assert!(sample.status.success(), "sample failed: {}", String::from_utf8_lossy(&sample.stderr));
    let open = format!(r#"open {{"path":{}}}"#, serde_json::to_string(dxf.to_str().expect("temp path")).expect("path JSON"));
    let out = run(&["run", "--metric", "--cmd", r#"line {"points":[[0,0],[10,0]]}"#, "--cmd", &open, "--cmd", r#"erase {"handles":["{last}"]}"#]);
    assert_needs_an_earlier_handle(&out);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `document.switch` changes the current drawing without adding one: a handle remembered from the
/// drawing left behind must not be used in the one switched to.
#[test]
fn last_is_cleared_when_document_switch_changes_drawings() {
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"line {"points":[[0,0],[10,0]]}"#,
        "--cmd",
        r#"new {"metric":true}"#,
        "--cmd",
        r#"line {"points":[[0,10],[10,10]]}"#,
        "--cmd",
        r#"document.switch {"index":0}"#,
        "--cmd",
        r#"erase {"handles":["{last}"]}"#,
    ]);
    assert_needs_an_earlier_handle(&out);
}

/// A handle a command returns after a switch belongs to the drawing now current, so it is kept.
#[test]
fn a_handle_returned_after_a_switch_is_last() {
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"line {"points":[[0,0],[10,0]]}"#,
        "--cmd",
        r#"new {"metric":true}"#,
        "--cmd",
        r#"document.switch {"index":0}"#,
        "--cmd",
        r#"line {"points":[[0,10],[10,10]]}"#,
        "--cmd",
        r#"erase {"handles":["{last}"]}"#,
        "--cmd",
        r#"entities {"type":"LINE"}"#,
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "exit {:?}\nstdout: {stdout}\nstderr: {stderr}", out.status);
    let r = last_json(&stdout);
    assert_eq!(r["count"].as_u64(), Some(1), "one line is left: {stdout}");
    let left: Vec<&str> = r["entities"].as_array().into_iter().flatten().filter_map(|e| e["handle"].as_str()).collect();
    assert_eq!(left, ["100"], "the line created after the switch was erased: {stdout}");
}

/// A script can change the current drawing too (`new {"metric":true}` at a script line), so the
/// remembered handle is cleared after a script that changed it.
#[test]
fn last_is_cleared_by_a_script_that_changes_drawings() {
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"line {"points":[[0,0],[10,0]]}"#,
        "--script",
        r#"new {"metric":true}"#,
        "--cmd",
        r#"erase {"handles":["{last}"]}"#,
    ]);
    assert_needs_an_earlier_handle(&out);
}

/// Only the exact token is a placeholder: ordinary JSON strings are left alone.
#[test]
fn ordinary_values_are_not_placeholders() {
    let dir = std::env::temp_dir().join(format!("cc-cli-last-placeholder-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let out_dxf = dir.join("text.dxf");
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"layout.set {"name":"Layout1"}"#,
        "--cmd",
        r#"mview {"p1":[20,20],"p2":[200,150]}"#,
        "--cmd",
        r#"text {"at":[0,0],"height":2,"text":"last and {last}"}"#,
        "--save",
        out_dxf.to_str().expect("temp path"),
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "exit {:?}\nstderr: {stderr}", out.status);
    let saved = std::fs::read_to_string(&out_dxf).expect("saved DXF");
    assert!(saved.contains("last and {last}"), "the text is stored literally");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Closing a non-active drawing does not change the active drawing UID, so `{last}` is preserved.
#[test]
fn last_is_preserved_when_closing_a_non_active_drawing() {
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"new {"metric":true}"#,
        "--cmd",
        r#"line {"points":[[0,0],[10,0]]}"#,
        "--cmd",
        r#"close {"index":0}"#,
        "--cmd",
        r#"erase {"handles":["{last}"]}"#,
        "--cmd",
        r#"entities {"type":"LINE"}"#,
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "exit {:?}\nstdout: {stdout}\nstderr: {stderr}", out.status);
    let r = last_json(&stdout);
    assert_eq!(r["count"].as_u64(), Some(0), "the line in the active drawing was erased: {stdout}");
}

/// Switching to the already-active drawing (case-insensitive `DOCUMENT.SWITCH`) keeps `{last}`.
#[test]
fn last_is_preserved_when_document_switch_targets_active_drawing() {
    let out = run(&[
        "run",
        "--metric",
        "--cmd",
        r#"line {"points":[[0,0],[10,0]]}"#,
        "--cmd",
        r#"DOCUMENT.SWITCH {"index":0}"#,
        "--cmd",
        r#"erase {"handles":["{last}"]}"#,
        "--cmd",
        r#"entities {"type":"LINE"}"#,
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "exit {:?}\nstdout: {stdout}\nstderr: {stderr}", out.status);
    let r = last_json(&stdout);
    assert_eq!(r["count"].as_u64(), Some(0), "the line in the active drawing was erased: {stdout}");
}

/// The results `steps` print, run as `--cmd`s on a new metric drawing.
fn results(steps: &[&str]) -> Vec<serde_json::Value> {
    let mut args = vec!["run", "--metric"];
    for &step in steps {
        args.extend(["--cmd", step]);
    }
    let out = run(&args);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "exit {:?}\nstdout: {stdout}\nstderr: {}", out.status, String::from_utf8_lossy(&out.stderr));
    stdout.lines().map(|l| serde_json::from_str(l).expect("a result is one line of JSON")).collect()
}

/// The handles in the result of `entities`.
fn entity_handles(r: &serde_json::Value) -> Vec<String> {
    r["entities"].as_array().into_iter().flatten().filter_map(|e| e["handle"].as_str()).map(str::to_string).collect()
}

/// `{last}` is still the point drawn after `setup` once `report`, given the handle of the last
/// object of `setup`, has named that object: erasing `{last}` leaves what `setup` made. Returns
/// that handle and the report.
fn assert_report_keeps_last(setup: &[&str], report: impl Fn(&str) -> String) -> (String, serde_json::Value) {
    let before = results(&[setup, &["entities {}"]].concat());
    let made = entity_handles(before.last().expect("the entities"));
    let subject = made.last().expect("an object to report on").clone();
    let report = report(&subject);
    let steps = [setup, &[r#"point {"at":[500,500]}"#, &report, r#"erase {"handles":["{last}"]}"#, "entities {}"]].concat();
    let after = results(&steps);
    // The results of `setup`, then the point's, then the report.
    let reported = after.get(before.len()).expect("the report").clone();
    assert!(reported.to_string().contains(&format!("\"{subject}\"")), "`{report}` names {subject}: {reported}");
    assert_eq!(entity_handles(after.last().expect("the entities")), made, "`{report}` changed what {{last}} is: {reported}");
    (subject, reported)
}

/// The worst case: `removed` lists handles of the other drawing, which name unrelated objects here.
#[test]
fn compare_keeps_last() {
    let setup = [r#"line {"points":[[0,0],[10,0]]}"#, r#"new {"metric":true}"#, r#"circle {"center":[50,50],"radius":5}"#];
    let (circle, r) = assert_report_keeps_last(&setup, |_| r#"compare {"document":0}"#.to_string());
    assert_eq!(r["removed"][0]["handle"].as_str(), Some(circle.as_str()), "the other drawing's line has the circle's handle: {r}");
}

#[test]
fn massprop_keeps_last() {
    let setup = [r#"circle {"center":[0,0],"radius":5}"#, r#"region {"handles":["{last}"]}"#];
    assert_report_keeps_last(&setup, |h| format!(r#"massprop {{"handles":["{h}"]}}"#));
}

#[test]
fn shapes_keeps_last() {
    assert_report_keeps_last(&[r#"circle {"center":[0,0],"radius":5}"#], |_| "shapes {}".to_string());
}

#[test]
fn loops_keeps_last() {
    let setup = [r#"line {"points":[[0,0],[10,0],[10,10]],"closed":true}"#];
    assert_report_keeps_last(&setup, |_| "loops {}".to_string());
}

#[test]
fn properties_keeps_last() {
    assert_report_keeps_last(&[r#"line {"points":[[0,0],[10,0]]}"#], |h| format!(r#"properties {{"handles":["{h}"]}}"#));
}

#[test]
fn constraints_dof_keeps_last() {
    assert_report_keeps_last(&[r#"line {"points":[[0,0],[10,0]]}"#], |h| format!(r#"constraints.dof {{"handles":["{h}"]}}"#));
}

#[test]
fn constraints_inspect_keeps_last() {
    let setup = [r#"line {"points":[[0,0],[10,0]]}"#, r#"gchorizontal {"h1":"{last}"}"#];
    assert_report_keeps_last(&setup, |_| "constraints.inspect {}".to_string());
}

/// AUDIT names the objects it finds fault with, here a line of zero length.
#[test]
fn audit_keeps_last() {
    let dir = std::env::temp_dir().join(format!("cc-cli-last-audit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let dxf = dir.join("zero.dxf");
    let line = "0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n30\n8\n0\n10\n5\n20\n5\n11\n5\n21\n5\n0\nENDSEC\n0\nEOF\n";
    std::fs::write(&dxf, line).expect("write the DXF");
    let open = format!("open {}", serde_json::json!({ "path": dxf }));
    assert_report_keeps_last(&[&open], |_| "audit {}".to_string());
    let _ = std::fs::remove_dir_all(&dir);
}

/// `drawing.inspect` lists the selection, and the drawing's first objects on request (#5062).
#[test]
fn drawing_inspect_keeps_last() {
    let circle = r#"circle {"center":[0,0],"radius":5}"#;
    assert_report_keeps_last(&[circle], |_| r#"drawing.inspect {"entities":true,"limit":1}"#.to_string());
    assert_report_keeps_last(&[circle, r#"select {"handles":["{last}"]}"#], |_| "drawing.inspect {}".to_string());
}

/// Steps that leave one reference of a block in the drawing.
const REFERENCE: [&str; 3] = [
    r#"circle {"center":[0,0],"radius":5}"#,
    r#"block {"name":"B","base":[0,0],"handles":["{last}"],"keep":"delete"}"#,
    r#"insert {"name":"B","at":[0,0]}"#,
];

/// XCLIP only reports on a reference when it queries the clip, asked to or by default (#5062).
#[test]
fn xclip_query_keeps_last() {
    for option in ["", r#","option":"query""#, r#","option":"Query""#, r#","option":"?""#] {
        assert_report_keeps_last(&REFERENCE, |h| format!(r#"xclip {{"handles":["{h}"]{option}}}"#));
    }
}

/// XCLIP's clip depth changes nothing, so its result doesn't become `{last}`.
#[test]
fn xclip_clipdepth_keeps_last() {
    for option in ["clipdepth", "Clipdepth", "c"] {
        assert_report_keeps_last(&REFERENCE, |h| format!(r#"xclip {{"handles":["{h}"],"option":"{option}"}}"#));
    }
}

/// The options of XCLIP that change the reference return it, so they do set `{last}`.
#[test]
fn xclip_change_sets_last() {
    let before = results(&[&REFERENCE[..], &["entities {}"]].concat());
    let reference = entity_handles(before.last().expect("the entities")).pop().expect("the reference");
    let clip = r#""rectangle":[[-1,-1],[1,1]]"#;
    for change in [clip.to_string(), format!(r#"{clip},"option":"new""#), r#""option":"delete""#.to_string()] {
        let xclip = format!(r#"xclip {{"handles":["{reference}"],{change}}}"#);
        let steps = [&REFERENCE[..], &[r#"point {"at":[500,500]}"#, &xclip, r#"erase {"handles":["{last}"]}"#, "entities {}"]].concat();
        let after = results(&steps);
        let left = after.last().expect("the entities");
        assert_eq!(left["count"].as_u64(), Some(1), "one object was erased: {left}");
        assert!(!entity_handles(left).contains(&reference), "`{xclip}` returned the reference, which was erased: {left}");
    }
}

/// XCLIP's `polyline` draws the clip's outline, so `{last}` is that polyline, not the reference (#5479).
#[test]
fn xclip_polyline_sets_last() {
    let before = results(&[&REFERENCE[..], &["entities {}"]].concat());
    let made = entity_handles(before.last().expect("the entities"));
    let reference = made.last().expect("the reference");
    let clip = format!(r#"xclip {{"handles":["{reference}"],"rectangle":[[-1,-1],[1,1]]}}"#);
    let outline = format!(r#"xclip {{"handles":["{reference}"],"option":"polyline"}}"#);
    let steps = [&REFERENCE[..], &[&clip, &outline, r#"erase {"handles":["{last}"]}"#, "entities {}"]].concat();
    let after = results(&steps);
    let drawn = &after[after.len() - 3]["polylines"];
    assert_eq!(drawn.as_array().map(Vec::len), Some(1), "XCLIP drew one polyline: {drawn}");
    assert_eq!(entity_handles(after.last().expect("the entities")), made, "the polyline was erased, not the reference");
}

/// A query finds objects to act on next, so it does set `{last}`.
#[test]
fn a_query_sets_last() {
    let circle = r#"circle {"center":[0,0],"radius":5}"#;
    let line = r#"line {"points":[[0,0],[10,0]]}"#;
    let r = results(&[circle, line, r#"entities {"type":"CIRCLE"}"#, r#"erase {"handles":["{last}"]}"#, "entities {}"]);
    let left = r.last().expect("the entities");
    assert_eq!(left["count"].as_u64(), Some(1), "{left}");
    assert_eq!(left["entities"][0]["type"].as_str(), Some("Line"), "the circle the query found was erased: {left}");
}
