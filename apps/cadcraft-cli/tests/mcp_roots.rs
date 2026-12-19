//! `cadcraft-cli mcp --automation-read-root <dir> --automation-write-root <dir>` (#1472): through
//! the MCP protocol, files open only from inside the read root and are saved, exported, plotted and
//! rendered only inside the write root; `..` and links that leave a root are refused, and nothing is
//! written outside. Without roots nothing changes.
// Integration tests: unwrapping and panicking on failure is fine here, unlike in shipped code (AGENTS.md › Never crash).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;

/// A folder of a test's own, removed when the test ends, also when it fails.
struct TestDir(PathBuf);

impl std::ops::Deref for TestDir {
    type Target = Path;
    /// The folder itself.
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    /// Removes the folder and all it holds; a failure here must not hide the test's own.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A new folder of this test's own: made here, so nothing else put it there first.
fn fresh_dir(tag: &str) -> TestDir {
    let mut n = 0u32;
    loop {
        let dir = std::env::temp_dir().join(format!("cc-mcp-roots-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return TestDir(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => panic!("{}: {e}", dir.display()),
        }
    }
}

/// A folder holding `in` (the read root, with `a.dxf`), `out` (the write root), `outside` (with
/// `b.dxf`) and `in2` (a sibling with the same prefix as `in`).
fn folders(tag: &str) -> TestDir {
    let base = fresh_dir(tag);
    for d in ["in", "out", "outside", "in2"] {
        std::fs::create_dir_all(base.join(d)).unwrap();
    }
    for p in ["in/a.dxf", "outside/b.dxf", "in2/c.dxf"] {
        let drawing = cadcraft_engine::doc::Drawing::new_imperial();
        std::fs::write(base.join(p), cadcraft_io::write(&drawing, "x.dxf").unwrap()).unwrap();
    }
    base
}

/// `p` as the text a tool call passes.
fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// One tool call's result: `isError` and its first text block.
struct Tool {
    error: bool,
    text: String,
}

/// Run `cadcraft-cli mcp` with `args`, initialise, then make each call in order.
fn run(args: &[&str], calls: &[(&str, Value)]) -> (Output, Vec<Tool>) {
    run_env(args, calls, &[])
}

/// [`run`], with `env` set for the server process (a private settings folder).
fn run_env(args: &[&str], calls: &[(&str, Value)], env: &[(&str, &str)]) -> (Output, Vec<Tool>) {
    let mut input = format!("{INIT}\n");
    for (i, (name, arguments)) in calls.iter().enumerate() {
        let req = json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
        input.push_str(&req.to_string());
        input.push('\n');
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_cadcraft-cli"))
        .arg("mcp")
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cadcraft-cli");
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes()).unwrap();
    }
    let out = child.wait_with_output().expect("wait for cadcraft-cli");
    let replies: Vec<Value> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let tools = calls
        .iter()
        .enumerate()
        .map(|(i, (name, arguments))| {
            let id = (i + 2) as u64;
            let reply = replies.iter().find(|v| v["id"] == id).unwrap_or_else(|| panic!("no reply to {name} {arguments}: {replies:?}"));
            assert!(reply.get("error").is_none() && reply["result"].is_object(), "{name} {arguments} got an error reply, not a tool result: {reply}");
            let result = &reply["result"];
            Tool { error: result["isError"] == true, text: result["content"][0]["text"].as_str().unwrap_or_default().to_string() }
        })
        .collect();
    (out, tools)
}

/// The call succeeded.
fn ok(t: &Tool) {
    assert!(!t.error, "should be allowed: {}", t.text);
}

/// The call was refused, saying `why`.
fn refused(t: &Tool, why: &str) {
    assert!(t.error, "should be refused ({why}): {}", t.text);
    assert!(t.text.contains(why), "should say `{why}`: {}", t.text);
}

/// `open` and every other read stay inside the read root or the write root.
#[test]
fn files_open_only_from_inside_the_read_root() {
    let base = folders("open");
    let (out, t) = run(
        &["--automation-read-root", &s(&base.join("in")), "--automation-write-root", &s(&base.join("out"))],
        &[
            ("open", json!({"path": s(&base.join("in/a.dxf"))})),
            ("open", json!({"path": s(&base.join("outside/b.dxf"))})),
            ("open", json!({"path": s(&base.join("in2/c.dxf"))})),
            ("open", json!({"path": format!("{}/../outside/b.dxf", s(&base.join("in")))})),
            ("execute", json!({"command": "circle", "params": {"center": [0, 0], "radius": 1}})),
        ],
    );
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    ok(&t[0]);
    refused(&t[1], "outside the read root");
    refused(&t[2], "outside the read root");
    refused(&t[3], "outside the read root");
    // A refused path is an ordinary tool error; the session keeps working.
    ok(&t[4]);
}

/// Writes stay inside the write root, the root itself is refused, and no temporary file is left outside.
#[test]
fn writes_go_only_into_the_write_root_and_leave_no_temp_file_outside() {
    let base = folders("write");
    let out = s(&base.join("out"));
    let (out_run, t) = run(
        &["--automation-read-root", &s(&base.join("in")), "--automation-write-root", &out],
        &[
            ("open", json!({"path": s(&base.join("in/a.dxf"))})),
            ("save", json!({"path": s(&base.join("out/saved.dxf"))})),
            ("save", json!({"path": s(&base.join("outside/saved.dxf"))})),
            ("save", json!({"path": s(&base.join("in/a.dxf"))})),
            ("save", json!({"path": format!("{}/../outside/up.dxf", s(&base.join("out")))})),
            ("save", json!({"path": out})),
            ("save", json!({"path": format!("{out}/../out")})),
            ("execute", json!({"command": "export", "params": {"path": s(&base.join("out/art.png")), "format": "png"}})),
            ("execute", json!({"command": "export", "params": {"path": s(&base.join("outside/art.png")), "format": "png"}})),
            ("render", json!({"path": s(&base.join("out/view.png"))})),
            ("render", json!({"path": s(&base.join("outside/view.png"))})),
            ("execute", json!({"command": "circle", "params": {"center": [0, 0], "radius": 1}})),
        ],
    );
    assert!(out_run.status.success(), "stderr: {}", String::from_utf8_lossy(&out_run.stderr));
    ok(&t[0]);
    ok(&t[1]);
    assert!(base.join("out/saved.dxf").is_file());
    refused(&t[2], "outside the write root");
    refused(&t[3], "outside the write root");
    refused(&t[4], "outside the write root");
    refused(&t[5], "the write root itself cannot be written");
    refused(&t[6], "the write root itself cannot be written");
    ok(&t[7]);
    assert!(base.join("out/art.png").is_file());
    refused(&t[8], "outside the write root");
    ok(&t[9]);
    assert!(base.join("out/view.png").is_file());
    refused(&t[10], "outside the write root");
    ok(&t[11]);

    assert!(!base.join("outside/saved.dxf").exists());
    assert!(!base.join("outside/art.png").exists());
    assert!(!base.join("outside/view.png").exists());
    // The save's temporary file is beside the destination, inside the root; none is outside.
    assert!(!base.join("outside/saved.dxf.cadcraft-tmp").exists());
    assert!(!base.join("outside/up.dxf.cadcraft-tmp").exists());
    assert!(!base.join("out.cadcraft-tmp").exists(), "writing to the root must not leave its temporary file beside it");
    let leftovers: Vec<String> =
        std::fs::read_dir(base.join("outside")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(leftovers, ["b.dxf"], "nothing was written outside the roots");
    let temps: Vec<String> =
        std::fs::read_dir(&*base).unwrap().filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.ends_with(".cadcraft-tmp")).collect();
    assert!(temps.is_empty(), "no temporary file beside or outside the roots: {temps:?}");
}

/// A read root allows no writes, while a write root also allows reads.
#[test]
fn a_read_root_allows_no_writes_and_a_write_root_allows_reads() {
    let base = folders("read-write");
    let (out, t) = run(
        &["--automation-read-root", &s(&base.join("in")), "--automation-write-root", &s(&base.join("in2"))],
        &[
            ("open", json!({"path": s(&base.join("in/a.dxf"))})),
            ("save", json!({"path": s(&base.join("in/new.dxf"))})),
            // QSAVE writes over the opened drawing's own path, which is in the read root only.
            ("save", json!({})),
            ("save", json!({"path": s(&base.join("in2/new.dxf"))})),
            // Reads are allowed under the write root: the agent can reopen what it saved.
            ("open", json!({"path": s(&base.join("in2/new.dxf"))})),
            ("open", json!({"path": s(&base.join("outside/b.dxf"))})),
        ],
    );
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    ok(&t[0]);
    refused(&t[1], "outside the write root");
    refused(&t[2], "outside the write root");
    assert!(!base.join("in/new.dxf").exists());
    ok(&t[3]);
    assert!(base.join("in2/new.dxf").is_file());
    ok(&t[4]);
    refused(&t[5], "outside the read root (or the write root)");
}

/// The shared plotter settings folder is outside the roots: every action refuses and it is unchanged.
#[test]
fn plotter_settings_outside_the_roots_are_refused() {
    let base = folders("plotters");
    let config = base.join("config");
    let settings = config.join("plotters");
    std::fs::create_dir_all(&settings).unwrap();
    let device = cadcraft_engine::doc::PlotterConfig {
        name: "Office".into(),
        description: "not the agent's".into(),
        papers: vec![cadcraft_engine::doc::DevicePaper { name: "A4".into(), width: 210.0, height: 297.0, margins: [5.0; 4] }],
        ..Default::default()
    };
    let file = settings.join("Office.plotter.json");
    let original = device.to_file_text();
    std::fs::write(&file, &original).unwrap();

    let text = original.clone();
    let (out, t) = run_env(
        &["--automation-read-root", &s(&base.join("in")), "--automation-write-root", &s(&base.join("out"))],
        &[
            ("execute", json!({"command": "plottermanager", "params": {}})),
            ("execute", json!({"command": "plottermanager", "params": {"action": "get", "name": "Office"}})),
            ("execute", json!({"command": "plottermanager", "params": {"action": "new", "name": "Leak", "output": "pdf"}})),
            ("execute", json!({"command": "plottermanager", "params": {"action": "set", "name": "Office", "description": "changed"}})),
            ("execute", json!({"command": "plottermanager", "params": {"action": "load", "text": text, "name": "Leaked Copy"}})),
            ("execute", json!({"command": "plottermanager", "params": {"action": "delete", "name": "Office"}})),
        ],
        &[("CADCRAFT_CONFIG_DIR", &s(&config))],
    );
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    refused(&t[0], "outside the read root (or the write root)");
    refused(&t[1], "unknown plotter");
    refused(&t[2], "outside the write root");
    refused(&t[3], "unknown plotter");
    refused(&t[4], "outside the write root");
    refused(&t[5], "unknown plotter");

    assert_eq!(std::fs::read_to_string(&file).unwrap(), original, "the shared file is unchanged");
    let names: Vec<String> = std::fs::read_dir(&settings).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["Office.plotter.json"], "nothing was created or deleted in the settings folder");
    assert!(!settings.join("Office.plotter.json.cadcraft-tmp").exists());
}

/// Without both roots the server doesn't start (AGENTS.md rule 18): nothing is opened or saved.
#[test]
fn without_both_roots_the_server_does_not_start() {
    let base = folders("none");
    let read = s(&base.join("in"));
    for args in [&[] as &[&str], &["--automation-read-root", read.as_str()]] {
        let out = Command::new(env!("CARGO_BIN_EXE_cadcraft-cli")).arg("mcp").args(args).stdin(Stdio::null()).output().expect("run cadcraft-cli");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("needs both --automation-read-root DIR and --automation-write-root DIR"), "{args:?}: {err}");
    }
}

/// A link inside a root leading out is refused for reads and writes.
#[cfg(unix)]
#[test]
fn links_out_of_a_root_are_refused() {
    let base = folders("links");
    std::os::unix::fs::symlink(base.join("outside"), base.join("out/away")).unwrap();
    std::os::unix::fs::symlink(base.join("outside/b.dxf"), base.join("in/leak.dxf")).unwrap();
    let (out, t) = run(
        &["--automation-read-root", &s(&base.join("in")), "--automation-write-root", &s(&base.join("out"))],
        &[("open", json!({"path": s(&base.join("in/leak.dxf"))})), ("save", json!({"path": s(&base.join("out/away/new.dxf"))}))],
    );
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    refused(&t[0], "outside the read root");
    refused(&t[1], "outside the write root");
    assert!(!base.join("outside/new.dxf").exists());
}

/// Each kind of command that touches a file is refused outside the roots.
#[test]
fn every_file_a_command_touches_is_held_to_the_roots() {
    let base = folders("commands");
    let drawing = cadcraft_engine::doc::Drawing::new_imperial();
    std::fs::write(base.join("in/x.dxf"), cadcraft_io::write(&drawing, "x.dxf").unwrap()).unwrap();
    std::fs::write(base.join("in/ok.scr"), "CIRCLE 0,0 1\n").unwrap();
    std::fs::write(base.join("outside/bad.scr"), "CIRCLE 0,0 1\n").unwrap();
    let (out, t) = run(
        &["--automation-read-root", &s(&base.join("in")), "--automation-write-root", &s(&base.join("out"))],
        &[
            ("open", json!({"path": s(&base.join("in/a.dxf"))})),
            // SCRIPT
            ("execute", json!({"command": "script", "params": {"path": s(&base.join("in/ok.scr"))}})),
            ("execute", json!({"command": "script", "params": {"path": s(&base.join("outside/bad.scr"))}})),
            // XATTACH reads the referenced drawing, INSERT and IMPORT read their files.
            ("execute", json!({"command": "xattach", "params": {"path": s(&base.join("in/x.dxf")), "name": "ok"}})),
            ("execute", json!({"command": "xattach", "params": {"path": s(&base.join("outside/b.dxf")), "name": "bad"}})),
            ("execute", json!({"command": "insert", "params": {"name": "blk", "file": s(&base.join("outside/b.dxf")), "at": [0, 0]}})),
            ("execute", json!({"command": "import", "params": {"path": s(&base.join("outside/b.dxf"))}})),
            // Support files (a linetype file here) and a plot style table.
            ("execute", json!({"command": "linetype", "params": {"file": s(&base.join("outside/b.dxf"))}})),
            ("execute", json!({"command": "stylesmanager", "params": {"action": "load", "path": s(&base.join("outside/b.dxf"))}})),
            // PLOT writes only inside the write root; the inside plot works.
            ("execute", json!({"command": "plot", "params": {"path": s(&base.join("out/plot.pdf"))}})),
            ("execute", json!({"command": "plot", "params": {"path": s(&base.join("outside/plot.pdf"))}})),
        ],
    );
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    ok(&t[0]);
    ok(&t[1]);
    refused(&t[2], "outside the read root");
    ok(&t[3]);
    refused(&t[4], "outside the read root");
    refused(&t[5], "outside the read root");
    refused(&t[6], "outside the read root");
    refused(&t[7], "outside the read root");
    refused(&t[8], "outside the read root");
    ok(&t[9]);
    assert!(base.join("out/plot.pdf").is_file());
    refused(&t[10], "outside the write root");
    assert!(!base.join("outside/plot.pdf").exists());
}

/// A root that can't be opened, or roots with `--connect` (which works inside the window's agent
/// folders), stop the server at startup.
#[test]
fn missing_roots_and_roots_with_connect_fail_at_startup() {
    let base = folders("bad-roots");
    let input = format!("{INIT}\n");
    let start = |args: &[&str]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cadcraft-cli"))
            .arg("mcp")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn cadcraft-cli");
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        child.wait_with_output().expect("wait for cadcraft-cli")
    };
    let out = start(&["--automation-read-root", &s(&base.join("nope")), "--automation-write-root", &s(&base.join("out"))]);
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot open the automation read root"));

    let out = start(&["--automation-read-root", &s(&base.join("in")), "--automation-write-root", &s(&base.join("in/a.dxf"))]);
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot open the automation write root"));

    let out = start(&["--connect", "127.0.0.1:1", "--automation-read-root", &s(&base.join("in"))]);
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("leave out --automation-read-root"));
}

/// A UNC, device or non-disk verbatim path is refused by the server before it is opened.
/// The reply names the prefix. It is not an operating-system error from opening the path.
#[cfg(windows)]
#[test]
fn a_network_path_is_refused_before_it_is_opened() {
    let base = folders("unc");
    let (out, t) = run(
        &["--automation-read-root", &s(&base.join("in")), "--automation-write-root", &s(&base.join("out"))],
        &[
            ("open", json!({"path": r"\\203.0.113.5\s\x.dwg"})),
            ("open", json!({"path": r"\\?\UNC\203.0.113.5\s\x.dwg"})),
            ("open", json!({"path": r"\\host@SSL\share\x.dwg"})),
            ("open", json!({"path": r"\\.\PhysicalDrive0"})),
            ("open", json!({"path": r"\\?\Volume{00000000-0000-0000-0000-000000000000}\x.dwg"})),
            ("execute", json!({"command": "circle", "params": {"center": [0, 0], "radius": 1}})),
        ],
    );
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let kinds = ["UNC", "UNC", "UNC", "device path", "verbatim path"];
    for (tool, kind) in t.iter().zip(kinds) {
        refused(tool, kind);
        assert!(!tool.text.contains("cannot resolve") && !tool.text.to_ascii_lowercase().contains("os error"), "{}", tool.text);
    }
    ok(&t[5]);
}

/// Each root flag may be given more than once: both read folders open, both write folders take a
/// save, a duplicate is accepted, and a folder between or beside the roots stays refused (#3764).
#[test]
fn each_root_flag_may_repeat() {
    let base = folders("repeat");
    std::fs::create_dir(base.join("out2")).unwrap();
    let (out, t) = run(
        &[
            "--automation-read-root",
            &s(&base.join("in")),
            "--automation-read-root",
            &s(&base.join("in2")),
            "--automation-read-root",
            &s(&base.join("in")),
            "--automation-write-root",
            &s(&base.join("out")),
            "--automation-write-root",
            &s(&base.join("out2")),
        ],
        &[
            ("open", json!({"path": s(&base.join("in/a.dxf"))})),
            ("open", json!({"path": s(&base.join("in2/c.dxf"))})),
            ("open", json!({"path": s(&base.join("outside/b.dxf"))})),
            ("save", json!({"path": s(&base.join("out/one.dxf"))})),
            ("save", json!({"path": s(&base.join("out2/two.dxf"))})),
            ("save", json!({"path": s(&base.join("in2/no.dxf"))})),
            ("save", json!({"path": s(&base.join("outside/no.dxf"))})),
            ("save", json!({"path": s(&base.join("out2"))})),
            ("open", json!({"path": s(&base.join("out2/two.dxf"))})),
        ],
    );
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    ok(&t[0]);
    ok(&t[1]);
    refused(&t[2], "outside the read root");
    ok(&t[3]);
    ok(&t[4]);
    refused(&t[5], "outside the write root");
    refused(&t[6], "outside the write root");
    refused(&t[7], "the write root itself cannot be written");
    ok(&t[8]);
    assert!(base.join("out/one.dxf").is_file() && base.join("out2/two.dxf").is_file());
    assert!(!base.join("in2/no.dxf").exists() && !base.join("outside/no.dxf").exists());
}
