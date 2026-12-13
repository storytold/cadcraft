//! WebAssembly plug-in management commands: `PLUGINLOAD`, `PLUGINUNLOAD`, `PLUGINLIST`.

use serde_json::{Value, json};

use super::{always, bad, str_param};
use crate::{Accept, CommandSpec, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("pluginload", "Load Plug-in...", run_pluginload)
            .enabled(always)
            .params("{path: .wasm file} | {name, data: base64} → {plugin}")
            .noundo()
            .interactive(|_| Ok(Box::new(PluginLoadM))),
        CommandSpec::new("pluginunload", "Unload Plug-in", run_pluginunload).enabled(always).params("{id: plugin id} → {unloaded}").noundo(),
        CommandSpec::new("pluginlist", "List Plug-ins", run_pluginlist).enabled(always).params("{} → {plugins: [...]}").noundo(),
    ]
}

fn is_wasm_path(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("wasm"))
}

fn read_wasm_source(p: &Value) -> Result<(String, Vec<u8>)> {
    if let Some(data) = str_param(p, "data") {
        let bytes = super::file::base64_decode(data).ok_or_else(|| bad("pluginload", "invalid base64"))?;
        let name = str_param(p, "name").unwrap_or("untitled.wasm").to_string();
        return Ok((name, bytes));
    }
    let path = str_param(p, "path")
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| bad("pluginload", "`path`, or `name` with `data` (base64), is required"))?;
    if !is_wasm_path(path) {
        return Err(bad("pluginload", format!("{path}: not a WebAssembly plug-in file (PLUGINLOAD loads .wasm files)")));
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err(bad("pluginload", format!("{path}: file paths are not available on the web build; pass `name` and base64 `data`")))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let file_path = std::path::Path::new(path);
        crate::file_access::check_read(file_path).map_err(|m| bad("pluginload", m))?;
        let bytes = crate::capped_read::read_capped(file_path, cadcraft_plugin::MAX_MODULE_BYTES)
            .map_err(|e| bad("pluginload", format!("{path}: can't read the file ({e})")))?;
        Ok((path.to_string(), bytes))
    }
}

fn run_pluginload(s: &mut Session, p: &Value) -> Result<Value> {
    let (source, bytes) = read_wasm_source(p)?;
    let summary = s.plugin_load_bytes(&source, &bytes)?;
    Ok(json!({ "plugin": summary }))
}

fn run_pluginunload(s: &mut Session, p: &Value) -> Result<Value> {
    let id = str_param(p, "id").filter(|v| !v.trim().is_empty()).ok_or_else(|| bad("pluginunload", "`id` is required"))?;
    let summary = s.plugin_unload(id)?;
    Ok(json!({ "unloaded": summary }))
}

fn run_pluginlist(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "plugins": s.plugin_list() }))
}

/// `PLUGINLOAD` typed at the command line: asks for the `.wasm` path.
struct PluginLoadM;

impl Interactive for PluginLoadM {
    fn name(&self) -> &'static str {
        "PLUGINLOAD"
    }
    fn prompt(&self, _: &Session) -> Prompt {
        Prompt::new("Enter name of WASM plug-in file to load", Accept::TEXT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel | Input::Enter) {
            return Ok(Step::Cancel);
        }
        let Input::Text(t) = i else { return Ok(Step::Continue) };
        let path = t.trim().trim_matches('"').to_string();
        if path.is_empty() {
            return Ok(Step::Cancel);
        }
        match run_pluginload(s, &json!({ "path": path })) {
            Ok(v) => {
                if let Some(id) = v.pointer("/plugin/id").and_then(Value::as_str) {
                    s.echo(format!("Loaded plug-in `{id}`."));
                }
                Ok(Step::Done)
            }
            Err(EngineError::BadParams { msg, .. }) | Err(EngineError::Other(msg)) => {
                s.echo(msg);
                Ok(Step::Done)
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use cadcraft_doc::EntityKind;

    fn b64_encode(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b0 = u32::from(chunk[0]);
            let b1 = chunk.get(1).copied().map_or(0, u32::from);
            let b2 = chunk.get(2).copied().map_or(0, u32::from);
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
            out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
        }
        out
    }

    fn wat_plugin(manifest_json: &str, data: &[(u32, &str)], run_body: &str) -> Vec<u8> {
        let m_off: u32 = 1024;
        let packed_m: u64 = (u64::from(m_off) << 32) | (manifest_json.len() as u64);
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut segs = format!(r#"(data (i32.const {m_off}) "{}")"#, esc(manifest_json));
        for (off, s) in data {
            segs.push_str(&format!("\n  (data (i32.const {off}) \"{}\")", esc(s)));
        }
        let src = format!(
            r#"
(module
  (import "cadcraft_host" "exec" (func $host_exec (param i32 i32 i32 i32) (result i32)))
  (import "cadcraft_host" "echo" (func $host_echo (param i32 i32)))
  (memory (export "memory") 1)
  (global $bump (mut i32) (i32.const 8192))
  {segs}
  (func (export "cadcraft_alloc") (param $len i32) (result i32)
    (local $ptr i32)
    (local.set $ptr (global.get $bump))
    (global.set $bump (i32.add (global.get $bump) (local.get $len)))
    (local.get $ptr))
  (func (export "cadcraft_dealloc") (param i32 i32))
  (func (export "cadcraft_manifest") (result i64)
    (i64.const {packed_m}))
  (func (export "cadcraft_run") (param i32 i32 i32 i32) (result i64)
    {run_body})
)
"#
        );
        wat::parse_str(&src).unwrap()
    }

    #[test]
    fn plugin_draws_entities_with_single_undo_and_unloads_cleanly() {
        let manifest = r#"{"api_version":1,"id":"shapes","name":"Shapes","version":"0.1.0","commands":[{"id":"twolines","label":"Two Lines","aliases":["tl2"]}]}"#;
        let cmd = "line";
        let p1 = r#"{"points":[[0,0],[10,0]]}"#;
        let p2 = r#"{"points":[[10,0],[10,10]]}"#;
        let ok = r#"{"ok":{"count":2}}"#;
        let wasm = wat_plugin(
            manifest,
            &[(2048, cmd), (2100, p1), (2200, p2), (2300, ok)],
            &format!(
                r#"
                (if (i32.le_s (call $host_exec (i32.const 2048) (i32.const {}) (i32.const 2100) (i32.const {})) (i32.const 0)) (then unreachable))
                (if (i32.le_s (call $host_exec (i32.const 2048) (i32.const {}) (i32.const 2200) (i32.const {})) (i32.const 0)) (then unreachable))
                (i64.const {})
                "#,
                cmd.len(),
                p1.len(),
                cmd.len(),
                p2.len(),
                (2300u64 << 32) | (ok.len() as u64),
            ),
        );

        let mut s = Session::new();
        let loaded = s.execute("pluginload", &json!({ "name": "shapes.wasm", "data": b64_encode(&wasm) })).unwrap();
        assert_eq!(loaded["plugin"]["id"], "shapes");
        assert_eq!(s.execute("pluginlist", &json!({})).unwrap()["plugins"].as_array().unwrap().len(), 1);

        // Execute via alias from programmatic execute AND via command line.
        let res = s.execute("tl2", &json!({})).unwrap();
        assert_eq!(res, json!({ "count": 2 }));
        let line_count = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
        assert_eq!(line_count, 2);

        // Both lines commit as ONE undo step.
        assert_eq!(s.undo().unwrap().as_deref(), Some("Two Lines"));
        assert_eq!(s.doc().unwrap().model.len(), 0);

        // Command-line invocation also works.
        s.cmdline("twolines").unwrap();
        assert_eq!(s.doc().unwrap().model.len(), 2);

        // Unload removes the plugin and its commands.
        s.execute("pluginunload", &json!({ "id": "shapes" })).unwrap();
        assert!(s.execute("twolines", &json!({})).is_err());
    }

    #[test]
    fn trapping_plugin_rolls_back_partial_drawing_edits() {
        let manifest = r#"{"api_version":1,"id":"crasher","name":"Crasher","version":"0.1.0","commands":[{"id":"halfdraw","label":"Half Draw"}]}"#;
        let cmd = "line";
        let p1 = r#"{"points":[[0,0],[5,5]]}"#;
        let wasm = wat_plugin(
            manifest,
            &[(2048, cmd), (2100, p1)],
            &format!(
                r#"
                (if (i32.gt_s (call $host_exec (i32.const 2048) (i32.const {}) (i32.const 2100) (i32.const {})) (i32.const 0))
                  (then unreachable))
                (i64.const 0)
                "#,
                cmd.len(),
                p1.len(),
            ),
        );

        let mut s = Session::new();
        s.execute("pluginload", &json!({ "name": "crasher.wasm", "data": b64_encode(&wasm) })).unwrap();
        assert!(s.execute("halfdraw", &json!({})).is_err());
        assert_eq!(s.doc().unwrap().model.len(), 0, "partial draw must roll back on guest trap");
    }

    #[test]
    fn readonly_plugin_and_forbidden_host_calls_are_refused() {
        let manifest =
            r#"{"api_version":1,"id":"ro","name":"ReadOnly","version":"0.1.0","commands":[{"id":"trywrite","label":"Try Write","readonly":true}]}"#;
        let cmd = "line";
        let p1 = r#"{"points":[[0,0],[1,1]]}"#;
        let err_resp = r#"{"err":"blocked"}"#;
        // If host_exec returns negative (error), return {"err":"blocked"}; otherwise return null ok.
        let wasm = wat_plugin(
            manifest,
            &[(2048, cmd), (2100, p1), (2200, err_resp)],
            &format!(
                r#"
                (if (i32.lt_s (call $host_exec (i32.const 2048) (i32.const {}) (i32.const 2100) (i32.const {})) (i32.const 0))
                  (then (return (i64.const {}))))
                (i64.const 0)
                "#,
                cmd.len(),
                p1.len(),
                (2200u64 << 32) | (err_resp.len() as u64),
            ),
        );

        let mut s = Session::new();
        s.execute("pluginload", &json!({ "name": "ro.wasm", "data": b64_encode(&wasm) })).unwrap();
        let err = s.execute("trywrite", &json!({})).unwrap_err();
        assert!(err.to_string().contains("blocked"), "unexpected error: {err}");
        assert_eq!(s.doc().unwrap().model.len(), 0);
    }
}
