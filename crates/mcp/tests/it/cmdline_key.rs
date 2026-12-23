//! The headless backend answers `cmdline.key` like `cmdline.input` and like the app's control
//! channel (`crates/ui-egui/tests/it/control_cmdline_key.rs`): a refused Enter is echoed and reported
//! in `error`, and the call itself succeeds.

use cadcraft_mcp::{Backend, Headless};
use serde_json::{Value, json};

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    k.sort();
    k
}

/// The `cmdline.state` fields plus `extra`.
fn want(b: &mut Headless, extra: &[&str]) -> Vec<String> {
    let mut k = keys(&b.call("cmdline.state", json!({})).unwrap());
    k.extend(extra.iter().map(ToString::to_string));
    k.sort();
    k
}

#[test]
fn refused_enter_is_echoed_and_reported_in_error() {
    // Enter repeats CLOSE, which needs an open drawing.
    let mut b = Headless::default();
    b.call("cmdline.input", json!({"text": "close"})).unwrap();
    let r = b.call("cmdline.key", json!({"key": "enter"})).unwrap();
    assert_eq!(keys(&r), want(&mut b, &["output", "error"]), "{r}");
    let e = r["error"].as_str().unwrap();
    assert!(!e.is_empty());
    assert!(r["output"].as_array().unwrap().iter().any(|l| l.as_str() == Some(e)), "{r}");
    assert!(r["history"].as_array().unwrap().iter().any(|l| l.as_str() == Some(e)), "{r}");
}

#[test]
fn accepted_keys_have_output_and_no_error() {
    let mut b = Headless::default();
    for key in ["enter", "escape"] {
        b.call("cmdline.input", json!({"text": "circle"})).unwrap();
        let r = b.call("cmdline.key", json!({ "key": key })).unwrap();
        assert_eq!(keys(&r), want(&mut b, &["output"]), "{key}: {r}");
        assert!(r["running"].is_null(), "{key}: {r}");
        assert!(r["output"].as_array().unwrap().iter().any(|l| l.as_str() == Some("*Cancel*")), "{key}: {r}");
    }
}

/// An input a running command refuses is reported like a line refused at `Command:`, once, and the
/// command keeps asking. The report is about this input only.
#[test]
fn input_a_running_command_refuses_is_reported_in_error() {
    for lines in [&["polygon", "2"][..], &["circle 0,0", "0"], &["line 0,0", "abc"], &["scale", "abc"], &["circle 0,0 0"], &["line 0,0", "abc 5,5"]] {
        let mut b = Headless::default();
        let mut r = Value::Null;
        for line in lines {
            assert!(r.get("error").is_none(), "{lines:?}: {r}");
            r = b.call("cmdline.input", json!({ "text": line })).unwrap();
        }
        let e = r["error"].as_str().unwrap_or_else(|| panic!("{lines:?}: {r}"));
        assert_eq!(r["output"].as_array().unwrap().iter().filter(|l| l.as_str() == Some(e)).count(), 1, "{lines:?}: {r}");
        assert!(r["running"].is_string(), "{lines:?}: {r}");
        let r = b.call("cmdline.key", json!({"key": "escape"})).unwrap();
        assert!(r.get("error").is_none(), "{lines:?}: {r}");
    }
}

/// The report is about this input: not about one a script left refused before it, nor about what a
/// LISP routine feeds a command itself.
#[test]
fn an_accepted_line_does_not_report_another_refusal() {
    let mut b = Headless::default();
    b.call("cmdline.script", json!({"text": "circle 0,0 0 5\n"})).unwrap();
    for line in ["circle 0,0 5", "(command \"circle\" \"0,0\" \"0\" \"5\")"] {
        let r = b.call("cmdline.input", json!({ "text": line })).unwrap();
        assert!(r.get("error").is_none(), "{line}: {r}");
        assert!(r["running"].is_null(), "{line}: {r}");
    }
}

/// Escape succeeds whatever the `*error*` of the routine it ends goes on to do.
#[test]
fn escape_does_not_report_what_an_error_handler_was_refused() {
    let dir = std::env::temp_dir().join(format!("cadcraft-escape-refusal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("cleanup.scr");
    std::fs::write(&script, "circle 0,0 0 5\n").unwrap();
    let path = script.to_string_lossy().replace('\\', "/");

    let mut b = Headless::default();
    let routine = format!("(progn (defun *error* (m) (command \"_.script\" \"{path}\")) (getpoint \"Point: \"))");
    let r = b.call("cmdline.input", json!({ "text": routine })).unwrap();
    assert!(r["prompt"].to_string().contains("Point"), "{r}");
    let r = b.call("cmdline.key", json!({"key": "escape"})).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(r["output"].to_string().contains("CIRCLE"), "the handler ran the script: {r}");
    assert!(r.get("error").is_none(), "{r}");
}
