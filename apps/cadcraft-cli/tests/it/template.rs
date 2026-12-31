//! `run --commands` templates: parameters, bounded expressions, named handle bindings, fail-closed
//! validation and bounded inputs (#4345).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn invoke(args: &[&str]) -> Run {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cadcraft_cli::run(args, &mut out, &mut err);
    Run { code, stdout: String::from_utf8_lossy(&out).into_owned(), stderr: String::from_utf8_lossy(&err).into_owned() }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("cc-cli-template-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        Scratch(dir)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().expect("utf-8 path").to_string()
    }

    fn write(&self, name: &str, body: impl AsRef<[u8]>) -> String {
        let p = self.path(name);
        if let Some(parent) = Path::new(&p).parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(&p, body).expect("write scratch file");
        p
    }

    fn write_json(&self, name: &str, value: &Value) -> String {
        self.write(name, serde_json::to_vec(value).expect("serialize JSON"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn info(path: &str) -> Value {
    let r = invoke(&["info", path, "--compact"]);
    assert_eq!(r.code, 0, "info {path}: {}", r.stderr);
    serde_json::from_str(&r.stdout).expect("info output is JSON")
}

fn extents(path: &str) -> (f64, f64, f64, f64) {
    let v = info(path);
    let e = v["extents"].as_array().expect("extents array");
    let lo = e[0].as_array().expect("lower left");
    let hi = e[1].as_array().expect("upper right");
    (lo[0].as_f64().expect("min x"), lo[1].as_f64().expect("min y"), hi[0].as_f64().expect("max x"), hi[1].as_f64().expect("max y"))
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

fn json_lines(stdout: &str) -> Vec<Value> {
    stdout.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).expect("JSON line")).collect()
}

/// `--params-file` supplies typed values and expressions; `--param` overrides the file, repeated
/// `--param` takes the last value, and derived coordinates change the geometry's extents.
#[test]
fn params_override_file_expressions_change_geometry() {
    let s = Scratch::new("params-geometry");
    let commands = s.write_json(
        "gate.json",
        &json!([
            {
                "command": "line",
                "params": {
                    "points": [
                        ["{{post}}", 0],
                        ["{{bay_width - post}}", 0],
                        ["{{bay_width - post}}", "{{bay_height - rail}}"],
                        ["{{post}}", "{{bay_height - rail}}"]
                    ],
                    "closed": true
                }
            },
            {
                "command": "line",
                "params": {
                    "points": [
                        ["{{post + (bay_width - 2 * post) / cols}}", 0],
                        ["{{post + (bay_width - 2 * post) / cols}}", "{{bay_height - rail}}"]
                    ]
                }
            }
        ]),
    );
    let params = s.write_json("vars.json", &json!({"bay_width": 100, "bay_height": 40, "post": 10, "rail": 5, "cols": 2}));
    let small = s.path("small.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &params, "--save", &small]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let results = json_lines(&r.stdout);
    assert_eq!(results.len(), 2, "one result line per entry: {}", r.stdout);
    assert_eq!(results[0]["handles"].as_array().map(Vec::len), Some(4), "closed frame: {}", results[0]);
    assert_eq!(results[1]["handles"].as_array().map(Vec::len), Some(1), "one baluster: {}", results[1]);
    let (x0, y0, x1, y1) = extents(&small);
    assert!(approx(x1 - x0, 100.0 - 2.0 * 10.0), "frame width from expressions: {}..{}", x0, x1);
    assert!(approx(y1 - y0, 40.0 - 5.0), "frame height from expressions: {}..{}", y0, y1);

    // --param overrides the file (last repeated value wins) and the expression follows.
    let wide = s.path("wide.dxf");
    let r = invoke(&[
        "run",
        "--metric",
        "--commands",
        &commands,
        "--params-file",
        &params,
        "--param",
        "bay_width=120",
        "--param",
        "bay_width=160",
        "--param",
        "cols=4",
        "--save",
        &wide,
    ]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let (wx0, wy0, wx1, wy1) = extents(&wide);
    assert!(wx1 - wx0 > x1 - x0 + 40.0, "wider bay has wider geometry: {} vs {}", wx1 - wx0, x1 - x0);
    assert!(approx(wy1 - wy0, y1 - y0), "height unchanged: {} vs {}", wy1 - wy0, y1 - y0);
    assert!(approx(wx1 - wx0, 160.0 - 2.0 * 10.0) && approx(wx0, 10.0) && approx(wy0, 0.0), "override win: {wx0},{wy0}..{wx1},{wy1}");
}

/// A sole `{{var}}` keeps the parameter's JSON type: a boolean drives `closed`, a number drives a
/// coordinate, and an integral expression result is a JSON integer.
#[test]
fn typed_substitution_and_integral_expressions() {
    let s = Scratch::new("typed");
    let commands = s.write_json(
        "typed.json",
        &json!([{
            "command":"line",
            "params": {
                "points": [[0, 0], ["{{width}}", 0], ["{{width}}", "{{height + 5}}"]],
                "closed": "{{closed}}"
            }
        }]),
    );
    let open = s.path("open.dxf");
    let r = invoke(&[
        "run",
        "--metric",
        "--commands",
        &commands,
        "--param",
        "width=20",
        "--param",
        "height=25",
        "--param",
        "closed=false",
        "--save",
        &open,
    ]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let results = json_lines(&r.stdout);
    assert_eq!(results[0]["handles"].as_array().map(Vec::len), Some(2), "closed=false: {}", results[0]);
    let (_, _, x1, y1) = extents(&open);
    assert!(approx(x1, 20.0) && approx(y1, 30.0), "typed number and expression coordinate: {x1}, {y1}");

    let closed = s.path("closed.dxf");
    let r = invoke(&[
        "run",
        "--metric",
        "--commands",
        &commands,
        "--param",
        "width=20",
        "--param",
        "height=25",
        "--param",
        "closed=true",
        "--save",
        &closed,
    ]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let results = json_lines(&r.stdout);
    assert_eq!(results[0]["handles"].as_array().map(Vec::len), Some(3), "closed=true adds the closing segment: {}", results[0]);
}

/// `{{pi}}` is the built-in expression constant, so a `pi` parameter name is refused.
#[test]
fn pi_is_an_expression_constant_not_a_parameter() {
    let s = Scratch::new("pi");
    let commands = s.write_json(
        "pi.json",
        &json!([
            {"command":"line","params":{"points":[[0,0],["{{2 * pi}}",0]]}},
            {"command":"line","params":{"points":[[0,0],[0,"{{pi}}"]]}}
        ]),
    );
    let out = s.path("pi.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--save", &out]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let (x0, y0, x1, y1) = extents(&out);
    assert!(approx(x1 - x0, 2.0 * std::f64::consts::PI), "width from 2*pi: {x0}..{x1}");
    assert!(approx(y1 - y0, std::f64::consts::PI), "height from pi: {y0}..{y1}");

    let r = invoke(&["run", "--metric", "--commands", &commands, "--param", "pi=3"]);
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(r.stderr.contains("pi") && r.stderr.contains("--param"), "{}", r.stderr);
    let params = s.write("pi.json", br#"{"pi":3}"#);
    let saved = s.path("should-not-exist.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &params, "--save", &saved]);
    assert_eq!(r.code, 2, "params-file key pi is rejected: {}", r.stderr);
    assert!(r.stderr.contains("pi") && r.stderr.contains("--params-file"), "{}", r.stderr);
    assert!(!Path::new(&saved).exists());
}

/// `as` keeps a single handle (substituted as a string), `append_to` collects a group (substituted
/// as a JSON array), and both feed native commands such as `mirror`, `arrayrect` and `move`.
#[test]
fn named_bindings_as_append_to_and_refs_feed_commands() {
    let s = Scratch::new("bindings");
    let commands = s.write_json(
        "bindings.json",
        &json!([
            {"command":"line","params":{"points":[[0,0],[0,40]]},"as":"left"},
            {"command":"line","params":{"points":[[10,0],[10,40]]},"append_to":"bars"},
            {"command":"line","params":{"points":[[20,0],[20,40]]},"append_to":"bars"},
            {"command":"mirror","params":{"handles":"{ref:bars}","p1":[0,0],"p2":[0,40]}},
            {"command":"arrayrect","params":{"handles":"{ref:bars}","cols":2,"rows":1,"colSpacing":30,"associative":false}},
            {"command":"move","params":{"handles":["{ref:left}"],"delta":[-10,0]}}
        ]),
    );
    let out = s.path("bindings.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--save", &out]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let results = json_lines(&r.stdout);
    assert_eq!(results.len(), 6, "one result line per entry: {}", r.stdout);
    assert_eq!(results[3]["handles"].as_array().map(Vec::len), Some(2), "mirror reflected the two bars: {}", results[3]);
    assert_eq!(results[4]["created"].as_u64(), Some(2), "arrayrect copied the two bars: {}", results[4]);
    assert_eq!(results[5]["moved"].as_u64(), Some(1), "move took the single left-post handle: {}", results[5]);
    let v = info(&out);
    assert_eq!(v["counts"]["Line"].as_u64(), Some(7), "3 source lines + 2 mirrored + 2 arrayed: {v}");
    let (x0, _, _, _) = extents(&out);
    assert!(approx(x0, -20.0), "mirrored bar at x=-20 is the leftmost line; moved post is at -10: min x {x0}");
}

/// `append_to` takes every handle XCLIP's `polyline` returned: the reference and the polyline it drew (#5479).
#[test]
fn append_to_takes_the_polyline_xclip_draws() {
    let s = Scratch::new("xclip");
    let commands = s.write_json(
        "xclip.json",
        &json!([
            {"command":"circle","params":{"center":[0,0],"radius":5},"as":"circle"},
            {"command":"block","params":{"name":"B","base":[0,0],"handles":["{ref:circle}"],"keep":"delete"}},
            {"command":"insert","params":{"name":"B","at":[0,0]},"as":"reference"},
            {"command":"xclip","params":{"handles":["{ref:reference}"],"rectangle":[[-1,-1],[1,1]]}},
            {"command":"xclip","params":{"handles":["{ref:reference}"],"option":"polyline"},"append_to":"both"},
            {"command":"entities"},
            {"command":"erase","params":{"handles":"{ref:both}"}},
            {"command":"entities"}
        ]),
    );
    let r = invoke(&["run", "--metric", "--commands", &commands]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let results = json_lines(&r.stdout);
    assert_eq!(results[5]["count"].as_u64(), Some(2), "the reference and the polyline: {}", results[5]);
    assert_eq!(results[7]["count"].as_u64(), Some(0), "both were in the group: {}", results[7]);
}

/// If a command changes the active drawing, earlier bindings are stale: a later `{ref:name}` fails
/// at runtime with exit 1 and no output is saved.
#[test]
fn bindings_reset_when_the_active_drawing_changes() {
    let s = Scratch::new("reset");
    let commands = s.write_json(
        "reset.json",
        &json!([
            {"command":"line","params":{"points":[[0,0],[10,0]]},"as":"post"},
            {"command":"new","params":{"metric":true}},
            {"command":"erase","params":{"handles":["{ref:post}"]}}
        ]),
    );
    let out = s.path("should-not-exist.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--save", &out]);
    assert_eq!(r.code, 1, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    assert!(r.stderr.contains("--commands") && r.stderr.contains("entry [2]") && r.stderr.contains("ref:post"), "{}", r.stderr);
    assert!(!r.stderr.contains("panicked"), "{}", r.stderr);
    assert!(!Path::new(&out).exists(), "nothing is saved after a runtime binding failure");
}

/// An intermediate `new` followed by `document.switch` back to the original drawing inside one
/// script still resets bindings: the drawing epoch moved even though the endpoint identity matches.
#[test]
fn bindings_reset_after_an_intermediate_drawing_switch_cycle() {
    let s = Scratch::new("aba");
    let commands = s.write_json(
        "aba.json",
        &json!([
            {"command":"line","params":{"points":[[0,0],[10,0]]},"as":"post"},
            {"command":"script","params":{"text":"new {\"metric\":true}\ndocument.switch {\"index\":0}"}},
            {"command":"erase","params":{"handles":["{ref:post}"]}}
        ]),
    );
    let out = s.path("should-not-exist.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--save", &out]);
    assert_eq!(r.code, 1, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    assert!(r.stderr.contains("--commands") && r.stderr.contains("entry [2]") && r.stderr.contains("ref:post"), "{}", r.stderr);
    assert!(!r.stderr.contains("panicked"), "{}", r.stderr);
    assert!(!Path::new(&out).exists(), "nothing is saved after a runtime binding failure");
}

/// Closing a non-active drawing (`CLOSE`) and switching to the already-active drawing
/// (`DOCUMENT.SWITCH`) preserve both `{last}` and named `{ref:...}` bindings.
#[test]
fn bindings_and_last_survive_noop_close_and_document_switch() {
    let s = Scratch::new("noop-close-switch");
    let commands = s.write_json(
        "noop.json",
        &json!([
            {"command":"new","params":{"metric":true}},
            {"command":"line","params":{"points":[[0,0],[10,0]]},"as":"post"},
            {"command":"CLOSE","params":{"index":0}},
            {"command":"DOCUMENT.SWITCH","params":{"index":0}},
            {"command":"erase","params":{"handles":["{ref:post}"]}},
            {"command":"line","params":{"points":[[0,5],[10,5]]}},
            {"command":"DOCUMENT.SWITCH","params":{"index":0}},
            {"command":"erase","params":{"handles":["{last}"]}}
        ]),
    );
    let out = s.path("noop.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--save", &out]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let v = info(&out);
    assert_eq!(v["entityCount"].as_u64(), Some(0), "both lines were erased: {v}");
}

/// A command that only reports on objects leaves `{last}` as it was, as with `--cmd` (#4835), while
/// an `as` on its own entry names the object it reports on.
#[test]
fn a_report_keeps_last_and_can_still_be_named() {
    let s = Scratch::new("report-last");
    let commands = s.write_json(
        "report.json",
        &json!([
            {"command":"circle","params":{"center":[0,0],"radius":5},"as":"circle"},
            {"command":"line","params":{"points":[[20,0],[30,0]]}},
            {"command":"properties","params":{"handles":["{ref:circle}"]},"as":"reported"},
            {"command":"erase","params":{"handles":["{last}"]}},
            {"command":"entities"},
            {"command":"erase","params":{"handles":["{ref:reported}"]}},
            {"command":"entities"}
        ]),
    );
    let r = invoke(&["run", "--metric", "--commands", &commands]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let lines = json_lines(&r.stdout);
    assert_eq!(lines[4]["count"].as_u64(), Some(1), "the line was erased: {}", lines[4]);
    assert_eq!(lines[4]["entities"][0]["type"].as_str(), Some("Circle"), "the circle is left: {}", lines[4]);
    assert_eq!(lines[6]["count"].as_u64(), Some(0), "the named circle was erased: {}", lines[6]);
}

/// A binding that needs a returned handle fails with exit 1 when the command returns none, without
/// saving; the successful engine result line is still published before the binding error.
#[test]
fn a_binding_without_a_returned_handle_fails_at_runtime() {
    let s = Scratch::new("no-handle");
    let commands = s.write_json(
        "no-handle.json",
        &json!([
            {"command":"line","params":{"points":[[0,0],[10,0]]},"as":"line1"},
            {"command":"erase","params":{"handles":["{ref:line1}"]},"as":"erased"}
        ]),
    );
    let out = s.path("should-not-exist.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--save", &out]);
    assert_eq!(r.code, 1, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    assert!(r.stderr.contains("entry [1]") && r.stderr.contains("erased") && r.stderr.contains("handle"), "{}", r.stderr);
    let lines = json_lines(&r.stdout);
    assert_eq!(lines.len(), 2, "both entry results print before the binding error: {}", r.stdout);
    assert_eq!(lines[0]["handles"].as_array().map(Vec::len), Some(1), "line result: {}", lines[0]);
    assert!(lines[1].is_object(), "the successful erase result prints before exit 1: {}", r.stdout);
    assert!(!Path::new(&out).exists());
}

/// Parameter values are literal data even when they spell `{last}` or `{ref:name}`: the static
/// phase wraps them as literals, so run-time placeholder expansion never touches them.
#[test]
fn parameter_values_never_become_runtime_handle_placeholders() {
    let s = Scratch::new("param-literal");
    let params = s.write_json("vars.json", &json!({"from_file": "{last}"}));
    let commands = s.write_json(
        "literals.json",
        &json!([
            {"command":"text","params":{"at":[0,0],"text":"{{from_file}}","height":5}},
            {"command":"text","params":{"at":[0,10],"text":"{{from_flag}}","height":5}}
        ]),
    );
    let out = s.path("literals.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &params, "--param", "from_flag={ref:missing}", "--save", &out]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let v = info(&out);
    assert_eq!(v["counts"]["Text"].as_u64(), Some(2), "both literal texts were created: {v}");
}

/// Static template, expression, entry-schema and binding errors are usage errors (exit 2) that name
/// the entry index and variable/expression, and happen before any drawing or output write.
#[test]
fn static_template_errors_fail_closed_before_any_output() {
    let s = Scratch::new("static-failures");
    let cases: Vec<(&str, Value, Vec<&str>)> = vec![
        ("missing variable", json!([{"command":"line","params":{"x":"{{width + missing}}"}}]), vec!["[0]", "missing", "width + missing"]),
        ("non numeric", json!([{"command":"line","params":{"x":"{{label * 2}}"}}]), vec!["[0]", "label", "number"]),
        ("division by zero", json!([{"command":"line","params":{"x":"{{width / 0}}"}}]), vec!["[0]", "division by zero"]),
        ("syntax", json!([{"command":"line","params":{"x":"{{1 +}}"}}]), vec!["[0]", "syntax"]),
        ("non finite", json!([{"command":"line","params":{"x":"{{1e308 * 1e308}}"}}]), vec!["[0]", "finite"]),
        ("too long", json!([{"command":"line","params":{"x":format!("{{{{{}1}}}}", "1+".repeat(600))}}]), vec!["[0]", "too long"]),
        ("unknown key", json!([{"command":"line","bogus":1}]), vec!["[0]", "unknown key", "bogus"]),
        ("missing command", json!([{"params":{}}]), vec!["[0]", "command"]),
        ("non object params", json!([{"command":"line","params":[]}]), vec!["[0]", "params"]),
        ("bad binding name", json!([{"command":"line","as":""}]), vec!["[0]", "binding name"]),
        ("reserved binding name", json!([{"command":"line","as":"pi"}]), vec!["[0]", "pi"]),
        ("as and append_to", json!([{"command":"line","as":"a","append_to":"b"}]), vec!["[0]", "cannot be used together"]),
        ("duplicate as", json!([{"command":"line","as":"p"},{"command":"line","as":"p"}]), vec!["[1]", "already defined"]),
        ("append after as", json!([{"command":"line","as":"g"},{"command":"line","append_to":"g"}]), vec!["[1]", "already defined by `as`"]),
        ("unknown ref", json!([{"command":"line","params":{"x":"{ref:unknown}"}}]), vec!["[0]", "unknown binding", "unknown"]),
        ("forward ref", json!([{"command":"line","params":{"x":"{ref:post}"}},{"command":"line","as":"post"}]), vec!["[0]", "unknown binding"]),
        ("same entry ref", json!([{"command":"line","as":"post","params":{"x":"{ref:post}"}}]), vec!["[0]", "unknown binding"]),
        ("malformed ref", json!([{"command":"line","params":{"x":"{ref:post"}}]), vec!["[0]", "malformed"]),
    ];
    for (i, (name, entries, needles)) in cases.into_iter().enumerate() {
        let commands = s.write_json(&format!("case-{i}.json"), &entries);
        let out = s.path(&format!("should-not-exist-{i}.dxf"));
        let r = invoke(&["run", "--metric", "--commands", &commands, "--param", "width=10", "--param", "label=gate", "--save", &out]);
        assert_eq!(r.code, 2, "{name}: stdout: {}\nstderr: {}", r.stdout, r.stderr);
        assert!(r.stdout.is_empty(), "{name}: no command may run: {}", r.stdout);
        assert!(r.stderr.contains("--commands"), "{name}: {}", r.stderr);
        for needle in needles {
            assert!(r.stderr.contains(needle), "{name}: missing {needle:?}: {}", r.stderr);
        }
        assert!(!r.stderr.contains("panicked"), "{name}: {}", r.stderr);
        assert!(!Path::new(&out).exists(), "{name}: nothing is saved on a usage error");
    }
}

/// `--param` and `--params-file` require `--commands`; malformed flags exit 2.
#[test]
fn parameter_flags_require_commands_and_validate_their_values() {
    let s = Scratch::new("flag-validation");
    let commands = s.write_json("c.json", &json!([]));
    let params = s.write_json("p.json", &json!({"width": 10}));
    for (name, args, needles) in [
        ("--param without --commands", vec!["run", "--metric", "--param", "width=10"], vec!["--param", "--commands"]),
        ("--params-file without --commands", vec!["run", "--metric", "--params-file", params.as_str()], vec!["--params-file", "--commands"]),
        ("--param missing =", vec!["run", "--metric", "--commands", commands.as_str(), "--param", "width"], vec!["--param", "K=V"]),
        (
            "--param bad name",
            vec!["run", "--metric", "--commands", commands.as_str(), "--param", "1width=10"],
            vec!["--param", "invalid parameter name", "1width"],
        ),
        ("--param pi", vec!["run", "--metric", "--commands", commands.as_str(), "--param", "pi=3"], vec!["--param", "pi"]),
        ("--param empty name", vec!["run", "--metric", "--commands", commands.as_str(), "--param", "=3"], vec!["--param", "invalid parameter name"]),
    ] {
        let r = invoke(&args);
        assert_eq!(r.code, 2, "{name}: stdout: {}\nstderr: {}", r.stdout, r.stderr);
        for needle in needles {
            assert!(r.stderr.contains(needle), "{name}: missing {needle:?}: {}", r.stderr);
        }
    }
}

/// `--params-file` accepts UTF-16 with a byte-order mark (as Windows PowerShell 5.1 writes), and
/// applies the same typed substitution and override rules.
#[test]
fn params_file_accepts_utf16_bom_and_param_overrides_it() {
    let s = Scratch::new("utf16");
    let commands = s.write_json(
        "utf16.json",
        &json!([{
            "command":"line",
            "params":{"points":[[0,0],["{{width}}",0],["{{width}}",30]],"closed":"{{closed}}"}
        }]),
    );
    let text = r#"{"width":120,"closed":true}"#;
    let le: Vec<u8> = [0xFFu8, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let params = s.write("vars-utf16.json", le);
    let out = s.path("from-file.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &params, "--save", &out]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let v = info(&out);
    assert_eq!(v["counts"]["Line"].as_u64(), Some(3), "closed=true from UTF-16 params: {v}");
    let (_, _, x1, _) = extents(&out);
    assert!(approx(x1, 120.0), "width from UTF-16 params: {x1}");

    let open = s.path("override.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &params, "--param", "closed=false", "--save", &open]);
    assert_eq!(r.code, 0, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    let v = info(&open);
    assert_eq!(v["counts"]["Line"].as_u64(), Some(2), "--param closed=false overrides file: {v}");
}

/// A `--params-file` read errors map to exit 1 and malformed content/oversized files to exit 2,
/// before any output is written.
#[test]
fn params_file_read_and_content_errors_follow_the_exit_convention() {
    let s = Scratch::new("params-errors");
    let commands = s.write_json("c.json", &json!([]));
    let missing = s.path("missing.json");
    let saved = s.path("saved.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &missing, "--save", &saved]);
    assert_eq!(r.code, 1, "missing file is I/O: {}", r.stderr);
    assert!(r.stderr.contains("--params-file") && r.stderr.contains("missing.json"), "{}", r.stderr);
    assert!(!Path::new(&saved).exists());

    let dir = s.path("folder");
    std::fs::create_dir_all(&dir).unwrap();
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &dir, "--save", &saved]);
    assert_eq!(r.code, 1, "a folder is an I/O error: {}", r.stderr);
    assert!(!Path::new(&saved).exists());

    for (i, (body, needle)) in [
        (b"{".as_slice(), "invalid JSON"),
        (b"[]".as_slice(), "JSON object"),
        (br#"{"pi":1}"#.as_slice(), "pi"),
        (br#"{"a-b":1}"#.as_slice(), "invalid parameter name"),
    ]
    .into_iter()
    .enumerate()
    {
        let p = s.write(&format!("bad-{i}.json"), body);
        let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &p, "--save", &saved]);
        assert_eq!(r.code, 2, "{needle}: {}", r.stderr);
        assert!(r.stderr.contains("--params-file") && r.stderr.contains(needle), "{needle}: {}", r.stderr);
        assert!(!Path::new(&saved).exists());
    }

    let big = s.write("huge.json", vec![b' '; (16 << 20) + 1]);
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &big, "--save", &saved]);
    assert_eq!(r.code, 2, "oversized params file: {}", r.stderr);
    assert!(r.stderr.contains("--params-file") && r.stderr.contains(&(16 << 20).to_string()), "{}", r.stderr);
    assert!(!Path::new(&saved).exists());
}

/// The output may not overwrite the `--params-file`, even by another spelling, hard link, symlink
/// or with `--in-place`.
#[test]
fn output_that_overwrites_the_params_file_is_refused() {
    let s = Scratch::new("params-overwrite");
    let commands = s.write_json("c.json", &json!([]));
    let params = s.write_json("vars.json", &json!({"width": 10}));
    let original = std::fs::read(&params).unwrap();
    std::fs::create_dir_all(s.path("sub")).unwrap();
    let dotted = format!("{}/sub/../vars.json", s.0.to_str().unwrap());
    let hard = s.path("hard.json");
    std::fs::hard_link(&params, &hard).expect("hard link");
    #[allow(unused_mut)]
    let mut spellings = vec![params.clone(), dotted, hard];
    #[cfg(unix)]
    {
        let link = s.path("link.json");
        std::os::unix::fs::symlink(&params, &link).expect("symlink");
        spellings.push(link);
    }
    for out in &spellings {
        for extra in [Vec::<&str>::new(), vec!["--in-place"]] {
            for flag in ["--save", "--export"] {
                let mut args = vec!["run", "--metric", "--commands", commands.as_str(), "--params-file", params.as_str(), flag, out.as_str()];
                args.extend(extra.iter().copied());
                let r = invoke(&args);
                assert_eq!(r.code, 2, "{flag} {out} {extra:?}: {}", r.stderr);
                assert!(r.stderr.contains("--params-file") && r.stderr.contains("overwrite"), "{flag} {out}: {}", r.stderr);
                assert!(r.stdout.is_empty(), "{flag} {out}: {}", r.stdout);
                assert_eq!(std::fs::read(&params).unwrap(), original, "{flag} {out}: params file changed");
            }
        }
    }
}

/// The combined statically resolved command parameters are capped at 16 MiB with exit 2 before
/// any output.
#[test]
fn resolved_output_over_budget_fails_before_save() {
    let s = Scratch::new("budget");
    let huge = "x".repeat(9 << 20);
    let params = s.write_json("vars.json", &json!({"big": huge}));
    let commands = s.write_json(
        "c.json",
        &json!([
            {"command":"line","params":{"x":"{{big}}"}},
            {"command":"line","params":{"x":"{{big}}"}}
        ]),
    );
    let saved = s.path("should-not-exist.dxf");
    let r = invoke(&["run", "--metric", "--commands", &commands, "--params-file", &params, "--save", &saved]);
    assert_eq!(r.code, 2, "stdout: {}\nstderr: {}", r.stdout, r.stderr);
    assert!(r.stderr.contains("--commands") && r.stderr.contains(&(16 << 20).to_string()), "{}", r.stderr);
    assert!(r.stdout.is_empty());
    assert!(!Path::new(&saved).exists());
}
