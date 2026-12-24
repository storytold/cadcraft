//! `cadcraft-cli send` against a stand-in for the app's control server (#3538).

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Exit code, stdout and stderr of `cadcraft-cli send ARGS`.
fn send(args: &[&str]) -> (i32, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cadcraft_cli::run([&["send"], args].concat(), &mut out, &mut err);
    (code, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned())
}

/// The app's side of one connection: it proves it holds `token`, answers one request with `reply`
/// (which gets the request's id) and returns every request it was sent after `hello`.
fn app(listener: TcpListener, token: String, mut reply: Value) -> JoinHandle<Vec<Value>> {
    std::thread::spawn(move || {
        // A `send` that never connects fails the test instead of leaving it waiting.
        listener.set_nonblocking(true).expect("nonblocking");
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut conn = loop {
            match listener.accept() {
                Ok((conn, _)) => break conn,
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => panic!("nothing connected: {e}"),
            }
        };
        conn.set_nonblocking(false).expect("blocking");
        let mut lines = BufReader::new(conn.try_clone().expect("clone")).lines();
        // `send` ends the connection, which can show as a reset.
        let mut next = || lines.next().and_then(Result::ok).map(|l| serde_json::from_str::<Value>(&l).expect("a request is JSON"));
        let hello = next().expect("hello");
        assert_eq!(hello["method"], "hello", "the app proves itself first: {hello}");
        assert!(hello.get("token").is_none(), "before that it gets no token: {hello}");
        let proof = cadcraft_mcp::control_token::server_proof(&token, hello["params"]["nonce"].as_str().unwrap_or_default());
        writeln!(conn, "{}", json!({"ok": true, "result": {"proof": proof}})).expect("write the proof");
        let Some(request) = next() else { return Vec::new() };
        reply["id"] = request["id"].clone();
        writeln!(conn, "{reply}").expect("write the reply");
        let mut requests = vec![request];
        requests.extend(std::iter::from_fn(next));
        requests
    })
}

/// `send ADDR ARGS` to an app that answers `reply`: what `send` printed and what the app was sent.
fn sent(args: &[&str], reply: Value) -> ((i32, String, String), Vec<Value>, String) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let token = cadcraft_mcp::control_token::issue(addr.port()).expect("issue token");
    let server = app(listener, token.clone(), reply);
    let printed = send(&[&[addr.to_string().as_str()], args].concat());
    let requests = server.join().expect("the app's thread");
    cadcraft_mcp::control_token::revoke(addr.port());
    (printed, requests, token)
}

#[test]
fn one_request_is_sent_and_its_result_printed() {
    let result = json!({"prompt": "Specify next point"});
    // The method goes to the app as it was typed, whether the app has it or not.
    let line = r#"{"text":"line 0,0"}"#;
    let cases = [(&["cmdline.input", line][..], json!({"text": "line 0,0"})), (&["cmdline.state"], json!({})), (&[" ping "], json!({}))];
    for (args, params) in cases {
        let ((code, out, err), requests, token) = sent(args, json!({"ok": true, "result": result}));
        assert_eq!((code, err.as_str()), (0, ""), "{args:?}");
        assert_eq!(out.lines().count(), 1, "{args:?}: {out}");
        assert_eq!(serde_json::from_str::<Value>(&out).expect("JSON"), result, "{args:?}");
        assert_eq!(requests.len(), 1, "{args:?}: {requests:?}");
        assert_eq!((&requests[0]["method"], &requests[0]["params"]), (&json!(args[0]), &params), "{args:?}");
        assert_eq!(requests[0]["token"], json!(token), "{args:?}");
    }
}

#[test]
fn a_null_result_prints_nothing() {
    let ((code, out, err), ..) = sent(&["ping"], json!({"ok": true, "result": null}));
    assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
}

#[test]
fn a_refused_request_prints_the_apps_error_and_fails() {
    let ((code, out, err), requests, _) = sent(&["no.such"], json!({"ok": false, "state": "not-run", "error": "unknown method"}));
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("no.such") && err.contains("unknown method"), "{err}");
    assert_eq!(requests.len(), 1, "{requests:?}");
}

/// A bad address, a missing method and parameters that are no JSON object are usage errors.
#[test]
fn bad_arguments_are_usage_errors_and_nothing_is_sent() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).expect("nonblocking");
    let addr = listener.local_addr().expect("local addr").to_string();
    let addr = addr.as_str();
    let missing = [&[][..], &["7979", "ping"], &["", "ping"], &[addr], &[addr, " "]];
    let malformed = ["[:7979", "127.0.0.1:1:7979", "::1:7979", "[::1:7979", "[127.0.0.1]:7979"].map(|a| [a, "ping"]);
    let malformed = malformed.iter().map(|a| &a[..]);
    for args in missing.into_iter().chain(malformed).chain([&[addr, "ping", "[1]"][..], &[addr, "ping", "{"], &[addr, "ping", ""]]) {
        let (code, out, err) = send(args);
        assert_eq!((code, out.as_str()), (2, ""), "{args:?}: {err}");
    }
    assert!(listener.accept().is_err(), "nothing connected");
}

#[test]
fn an_app_that_is_not_there_is_named() {
    let addr = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).expect("a free port").to_string();
    let (code, out, err) = send(&[&addr, "ping"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains(&addr) && err.contains("--control PORT"), "{err}");
    // A name and an IPv6 address in brackets are addresses too.
    for host in ["localhost", "[::1]"] {
        let addr = addr.replace("127.0.0.1", host);
        let (code, _, err) = send(&[&addr, "ping"]);
        assert_eq!(code, 1, "{addr}: {err}");
    }
}
