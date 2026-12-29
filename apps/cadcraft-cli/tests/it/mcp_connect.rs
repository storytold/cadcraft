//! `cadcraft-cli mcp --connect` end to end: a missing address must fail startup instead of
//! serving drawing edits from a headless session (#103); a real address still bridges.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
const CIRCLE: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"execute","arguments":{"command":"circle","params":{"center":[5,5],"radius":2}}}}"#;

fn mcp(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cadcraft-cli"))
        .arg("mcp")
        .args(args)
        // No settings folder: plain `mcp` can't find a window and serves headless, whatever the
        // ArtCraft Launcher's switch says on this computer.
        .env("CADCRAFT_CONFIG_DIR", "")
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

/// Reopen a drawing made here with the CLI. The confined headless server
/// should find the same overridden dimension and return a selectable handle.
#[test]
fn dimension_audit_preserves_architectural_text_across_cli_and_mcp() {
    let dir = std::env::temp_dir().join(format!("cadcraft-dimaudit-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("spans.dxf");
    let file = path.to_str().unwrap();
    let cli = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_cadcraft-cli")).arg("run").args(args).env("CADCRAFT_CONFIG_DIR", "").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        replies(&out)
    };
    cli(&[
        "--cmd",
        r#"dimlinear {"p1":[0,0],"p2":[555,0],"at":[250,15],"text":"46'-4\""}"#,
        "--cmd",
        r#"dimoverride {"handles":["{last}"],"DIMLUNIT":4,"DIMDEC":2}"#,
        "--save",
        file,
    ]);
    let report = &cli(&[file, "--cmd", r#"dimaudit {"tolerance":1}"#])[0];
    let finding = &report["flagged"][0];
    assert_eq!(finding["measuredText"], "46'-3\"");
    assert_eq!(finding["shown"], "46'-4\"");
    assert_eq!(finding["delta"], 1.);
    let call =
        |id: u64, name: &str, arguments: Value| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}});
    let open = call(2, "open", json!({"path":file}));
    let audit = call(3, "audit_dimensions", json!({"tolerance":1}));
    let select = call(4, "execute", json!({"command":"select","params":{"handles":[finding["handle"]]}}));
    let root = dir.to_str().unwrap();
    let out = mcp(&["--headless", "--automation-read-root", root, "--automation-write-root", root], &format!("{INIT}\n{open}\n{audit}\n{select}\n"));
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_dir(dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let r = replies(&out);
    let answer = |n: usize| serde_json::from_str::<Value>(r[n]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(answer(2), *report);
    assert_eq!(answer(3)["handles"], json!([finding["handle"]]));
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

#[test]
fn no_connect_still_serves_headless() {
    let out = mcp(&[], &format!("{INIT}\n{CIRCLE}\n"));
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let r = replies(&out);
    let instructions = r.iter().find(|v| v["id"] == 1).and_then(|v| v["result"]["instructions"].as_str()).unwrap_or_default();
    assert!(instructions.contains("Backend: headless"), "{instructions}");
    let circle = r.iter().find(|v| v["id"] == 2).map(|v| &v["result"]);
    assert!(circle.is_some_and(|c| c.is_object() && c.get("isError").is_none()), "{r:?}");
}

#[test]
fn connect_with_address_routes_to_that_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr").to_string();
    let port = listener.local_addr().expect("local addr").port();
    // As the app does: write the session token, and prove holding it when the bridge says hello.
    let token = cadcraft_mcp::control_token::issue(port).expect("issue token");
    let server = std::thread::spawn(move || {
        let (conn, _) = listener.accept().expect("accept");
        let mut reader = BufReader::new(conn.try_clone().expect("clone"));
        let mut line = String::new();
        reader.read_line(&mut line).expect("read hello");
        let hello: Value = serde_json::from_str(&line).expect("json hello");
        assert_eq!(hello["method"], "hello", "the bridge says hello first: {line}");
        let proof = cadcraft_mcp::control_token::server_proof(&token, hello["params"]["nonce"].as_str().unwrap_or_default());
        writeln!(&conn, "{}", json!({"id": hello["id"], "ok": true, "result": {"proof": proof}})).expect("write proof");
        line.clear();
        reader.read_line(&mut line).expect("read request");
        let req: Value = serde_json::from_str(&line).expect("json request");
        let reply = json!({"id": req["id"], "ok": true, "result": {"fixture": "loopback"}});
        let mut w = conn;
        writeln!(w, "{reply}").expect("write reply");
        req
    });
    let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ui_inspect","arguments":{}}}"#;
    let out = mcp(&["--connect", &addr], &format!("{INIT}\n{call}\n"));
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let req = server.join().expect("server thread");
    cadcraft_mcp::control_token::revoke(port);
    assert_eq!(req["method"], "ui.inspect");
    let r = replies(&out);
    let instructions = r.iter().find(|v| v["id"] == 1).and_then(|v| v["result"]["instructions"].as_str()).unwrap_or_default();
    assert!(instructions.contains(&format!("connected to CADCraft at {addr}")), "{instructions}");
    let text = r.iter().find(|v| v["id"] == 2).and_then(|v| v["result"]["content"][0]["text"].as_str()).unwrap_or_default();
    assert!(text.contains("loopback"), "{r:?}");
    // Still served for one release, with the way forward on stderr.
    assert!(String::from_utf8_lossy(&out.stderr).contains("`mcp --connect` is deprecated"));
}

#[test]
fn connect_to_closed_port_fails() {
    let addr = {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        l.local_addr().expect("local addr").to_string()
    };
    let out = mcp(&["--connect", &addr], &format!("{INIT}\n"));
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot connect to"));
}
