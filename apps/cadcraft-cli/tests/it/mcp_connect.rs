//! `cadcraft-cli mcp` end to end: without `--connect` it starts only with both automation roots
//! (AGENTS.md rule 18); `--connect` with a missing address fails startup instead of serving
//! drawing edits from a headless session (#103), and one where no window keeps agents to its
//! folders (an app's `--control` port) is refused before anything is served.

use std::io::Write;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
const CIRCLE: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"execute","arguments":{"command":"circle","params":{"center":[5,5],"radius":2}}}}"#;

fn mcp(args: &[&str], input: &str) -> Output {
    mcp_in("", args, input)
}

/// `mcp` with its settings folder `config_dir` (blank: none, so plain `mcp` can't find a window
/// and serves headless, whatever the agent settings on this computer say).
fn mcp_in(config_dir: &str, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cadcraft-cli"))
        .arg("mcp")
        .args(args)
        .env("CADCRAFT_CONFIG_DIR", config_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cadcraft-cli");
    if let Some(mut stdin) = child.stdin.take() {
        // The process may exit before reading stdin (that is the point); ignore a broken pipe.
        let _ = stdin.write_all(input.as_bytes());
    }
    child.wait_with_output().expect("wait for cadcraft-cli")
}

fn replies(out: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

#[test]
fn connect_without_address_fails_before_serving() {
    let input = format!("{INIT}\n{CIRCLE}\n");
    // clap names an unknown flag rather than the value it left missing.
    for (args, named) in
        [(&["--connect"][..], "--connect <HOST:PORT>"), (&["--connect", ""], "--connect <HOST:PORT>"), (&["--connect", "--foo"], "'--foo'")]
    {
        let out = mcp(args, &input);
        assert_eq!(out.status.code(), Some(2), "{args:?} is a usage error");
        assert!(out.stdout.is_empty(), "{args:?} must not answer MCP requests: {}", String::from_utf8_lossy(&out.stdout));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(named), "{args:?}: {err}");
    }
}

/// An empty folder of its own for this test.
fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cadcraft-cli-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp folder");
    dir
}

/// Without `--connect`, `mcp` refuses to start unless both roots are given, also `--headless`.
#[test]
fn plain_mcp_without_both_roots_refuses() {
    let root = temp("one-root").to_string_lossy().into_owned();
    let root = root.as_str();
    for args in [&[] as &[&str], &["--headless"], &["--automation-read-root", root], &["--headless", "--automation-write-root", root]] {
        let out = mcp(args, &format!("{INIT}\n{CIRCLE}\n"));
        assert_eq!(out.status.code(), Some(2), "{args:?} is a usage error");
        assert!(out.stdout.is_empty(), "{args:?} must not answer MCP requests: {}", String::from_utf8_lossy(&out.stdout));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("needs both --automation-read-root DIR and --automation-write-root DIR"), "{args:?}: {err}");
    }
}

#[test]
fn plain_mcp_with_both_roots_serves_headless() {
    let root = temp("roots").to_string_lossy().into_owned();
    let out = mcp(&["--automation-read-root", &root, "--automation-write-root", &root], &format!("{INIT}\n{CIRCLE}\n"));
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let r = replies(&out);
    let instructions = r.iter().find(|v| v["id"] == 1).and_then(|v| v["result"]["instructions"].as_str()).unwrap_or_default();
    assert!(instructions.contains("Backend: headless"), "{instructions}");
    let circle = r.iter().find(|v| v["id"] == 2).map(|v| &v["result"]);
    assert!(circle.is_some_and(|c| c.is_object() && c.get("isError").is_none()), "{r:?}");
}

/// An app's `--control` port keeps agents inside no folders: `--connect` to it is refused at
/// startup, without a word sent there, and says why. So is a port nothing listens on.
#[test]
fn connect_refuses_a_port_where_no_window_keeps_agents_to_folders() {
    let settings = temp("no-window").to_string_lossy().into_owned();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).expect("nonblocking");
    let addr = listener.local_addr().expect("local addr").to_string();
    let out = mcp_in(&settings, &["--connect", &addr], &format!("{INIT}\n"));
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "{}", String::from_utf8_lossy(&out.stdout));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.starts_with(&format!("error: cannot connect to {addr}:")) && err.contains("keeps agents inside no folders"), "{err}");
    assert!(listener.accept().is_err(), "the --control port was dialled");

    drop(listener);
    let out = mcp_in(&settings, &["--connect", &addr], &format!("{INIT}\n"));
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot connect to"));
}
