//! Sandboxed WebAssembly plug-in runtime for CADCraft.
//!
//! Plug-ins are pure WebAssembly modules (`wasm32-unknown-unknown`) run inside `wasmi` with zero
//! ambient OS authority (no WASI filesystem, network or process access), deterministic fuel
//! metering, linear-memory caps and a minimal JSON-over-linear-memory host ABI (`cadcraft_host`).
//! Because `wasmi` is pure Rust, the same `.wasm` plug-in runs on desktop, CLI and web builds.

mod manifest;
mod runtime;

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use wasmi::{Engine, Module};

pub use manifest::{PluginCommandSpec, PluginManifest};

/// Current plug-in ABI version.
pub const ABI_VERSION: u32 = 1;
/// Maximum accepted `.wasm` module size in bytes (16 MiB).
pub const MAX_MODULE_BYTES: usize = 16 * 1024 * 1024;
/// Default per-invocation linear memory ceiling (32 MiB).
pub const MAX_MEMORY_BYTES: usize = 32 * 1024 * 1024;
/// Default per-invocation WebAssembly table element ceiling.
pub const MAX_TABLE_ELEMENTS: usize = 10_000;
/// Default per-invocation instruction fuel budget.
pub const DEFAULT_FUEL_LIMIT: u64 = 50_000_000;
/// Maximum loaded plug-ins in one registry.
pub const MAX_PLUGINS: usize = 64;
/// Maximum commands one plug-in may register.
pub const MAX_COMMANDS_PER_PLUGIN: usize = 64;
/// Maximum manifest JSON size in bytes (256 KiB).
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// Maximum JSON payload passed between host and guest (4 MiB).
pub const MAX_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
/// Maximum message length for a single `echo` call (4 KiB).
pub const MAX_ECHO_BYTES: usize = 4 * 1024;
/// Default cap on host calls per plug-in invocation.
pub const MAX_HOST_CALLS: u32 = 10_000;
/// Maximum unread host result handles kept alive per invocation.
pub const MAX_RESULT_HANDLES: usize = 256;

/// Resource limits enforced on every plug-in invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub fuel_limit: u64,
    pub memory_bytes: usize,
    pub table_elements: usize,
    pub max_host_calls: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self { fuel_limit: DEFAULT_FUEL_LIMIT, memory_bytes: MAX_MEMORY_BYTES, table_elements: MAX_TABLE_ELEMENTS, max_host_calls: MAX_HOST_CALLS }
    }
}

/// Errors produced while loading, validating or running a WebAssembly plug-in.
#[derive(Debug, Error)]
pub enum PluginError {
    #[error("plugin module is too large ({size} bytes; max {max})")]
    ModuleTooLarge { size: usize, max: usize },
    #[error("cannot load more than {max} plugins in one session")]
    TooManyPlugins { max: usize },
    #[error("invalid WebAssembly plugin module: {0}")]
    InvalidModule(String),
    #[error("invalid plugin manifest: {0}")]
    InvalidManifest(String),
    #[error("unsupported plugin API version {found} (host supports {supported})")]
    UnsupportedApiVersion { found: u32, supported: u32 },
    #[error("plugin `{0}` is already loaded")]
    DuplicatePlugin(String),
    #[error("unknown plugin `{0}`")]
    UnknownPlugin(String),
    #[error("unknown plugin command `{0}`")]
    UnknownCommand(String),
    #[error("command `{command}` is already registered by {owner}")]
    CommandCollision { command: String, owner: String },
    #[error("plugin exceeded instruction fuel budget ({limit})")]
    OutOfFuel { limit: u64 },
    #[error("plugin exceeded linear memory limit")]
    MemoryLimitExceeded,
    #[error("plugin exceeded host call limit ({limit})")]
    HostCallLimitExceeded { limit: u32 },
    #[error("plugin trapped: {0}")]
    GuestTrap(String),
    #[error("{0}")]
    GuestError(String),
    #[error("invalid plugin memory buffer: {0}")]
    InvalidGuestBuffer(String),
}

/// Host capabilities exposed to a running plug-in.
pub trait PluginHost {
    /// Execute a host command with JSON parameters, returning its JSON result or an error message.
    fn exec(&mut self, cmd: &str, params: &Value) -> Result<Value, String>;
    /// Print a message to the host command line / output log.
    fn echo(&mut self, msg: &str);
    /// Return host metadata JSON (`app`, `version`, `api_version`).
    fn host_info(&self) -> Value;
}

/// Public summary of a loaded plug-in (for `PLUGINLIST` and UI listings).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PluginSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub source: String,
    pub commands: Vec<PluginCommandSpec>,
}

struct LoadedPlugin {
    source: String,
    manifest: PluginManifest,
    module: Module,
}

impl LoadedPlugin {
    fn summary(&self) -> PluginSummary {
        PluginSummary {
            id: self.manifest.id.clone(),
            name: self.manifest.name.clone(),
            version: self.manifest.version.clone(),
            description: self.manifest.description.clone(),
            source: self.source.clone(),
            commands: self.manifest.commands.clone(),
        }
    }
}

/// Registry of loaded, compiled WebAssembly plug-ins for one session.
pub struct PluginRegistry {
    engine: Engine,
    plugins: BTreeMap<String, LoadedPlugin>,
    /// Lowercase command id or alias -> `(plugin_id, canonical_command_id)`.
    commands: BTreeMap<String, (String, String)>,
    limits: Limits,
}

impl Default for PluginRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginRegistry {
    /// Create an empty registry with default sandbox limits.
    pub fn new() -> Self {
        Self::with_limits(Limits::default())
    }

    /// Create an empty registry with custom sandbox limits.
    pub fn with_limits(limits: Limits) -> Self {
        Self { engine: runtime::build_engine(), plugins: BTreeMap::new(), commands: BTreeMap::new(), limits }
    }

    /// Current sandbox limits.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Compile, validate and register a `.wasm` plug-in module.
    ///
    /// `reserved` returns `true` for command names already owned by the host (built-ins / aliases),
    /// preventing a plug-in from shadowing built-in commands.
    pub fn load_bytes(&mut self, source: impl Into<String>, bytes: &[u8], reserved: impl Fn(&str) -> bool) -> Result<PluginSummary, PluginError> {
        if bytes.len() > MAX_MODULE_BYTES {
            return Err(PluginError::ModuleTooLarge { size: bytes.len(), max: MAX_MODULE_BYTES });
        }
        if self.plugins.len() >= MAX_PLUGINS {
            return Err(PluginError::TooManyPlugins { max: MAX_PLUGINS });
        }
        let (module, manifest) = runtime::compile_and_read_manifest(&self.engine, bytes, &self.limits)?;
        if self.plugins.contains_key(&manifest.id) {
            return Err(PluginError::DuplicatePlugin(manifest.id));
        }
        // Check all command ids and aliases for collisions before mutating the registry.
        for cmd in &manifest.commands {
            for name in std::iter::once(cmd.id.as_str()).chain(cmd.aliases.iter().map(String::as_str)) {
                if reserved(name) {
                    return Err(PluginError::CommandCollision { command: name.to_string(), owner: "built-in command".into() });
                }
                if let Some((owner, _)) = self.commands.get(name) {
                    return Err(PluginError::CommandCollision { command: name.to_string(), owner: format!("plugin `{owner}`") });
                }
            }
        }
        let plugin_id = manifest.id.clone();
        for cmd in &manifest.commands {
            self.commands.insert(cmd.id.clone(), (plugin_id.clone(), cmd.id.clone()));
            for alias in &cmd.aliases {
                self.commands.insert(alias.clone(), (plugin_id.clone(), cmd.id.clone()));
            }
        }
        let loaded = LoadedPlugin { source: source.into(), manifest, module };
        let summary = loaded.summary();
        self.plugins.insert(plugin_id, loaded);
        Ok(summary)
    }

    /// Unload a plug-in by its manifest `id` and remove all of its registered commands.
    pub fn unload(&mut self, plugin_id: &str) -> Result<PluginSummary, PluginError> {
        let key = plugin_id.trim().to_ascii_lowercase();
        let loaded = self.plugins.remove(&key).ok_or_else(|| PluginError::UnknownPlugin(plugin_id.to_string()))?;
        self.commands.retain(|_, (owner, _)| owner != &key);
        Ok(loaded.summary())
    }

    /// List all loaded plug-ins sorted by id.
    pub fn list(&self) -> Vec<PluginSummary> {
        self.plugins.values().map(LoadedPlugin::summary).collect()
    }

    /// Resolve a command name or alias (case-insensitive) to `(plugin_id, command_spec)`.
    pub fn resolve(&self, name: &str) -> Option<(&str, &PluginCommandSpec)> {
        let key = name.trim().to_ascii_lowercase();
        let (plugin_id, cmd_id) = self.commands.get(&key)?;
        let plugin = self.plugins.get(plugin_id)?;
        let spec = plugin.manifest.commands.iter().find(|c| c.id == *cmd_id)?;
        Some((plugin_id.as_str(), spec))
    }

    /// All canonical command names registered by loaded plug-ins, sorted.
    pub fn command_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.plugins.values().flat_map(|p| p.manifest.commands.iter().map(|c| c.id.clone())).collect();
        names.sort();
        names
    }

    /// Execute a registered plug-in command in a fresh sandboxed `wasmi` instance.
    pub fn run(&self, name: &str, params: &Value, host: &mut dyn PluginHost) -> Result<Value, PluginError> {
        let key = name.trim().to_ascii_lowercase();
        let (plugin_id, cmd_id) = self.commands.get(&key).ok_or_else(|| PluginError::UnknownCommand(name.to_string()))?;
        let plugin = self.plugins.get(plugin_id).ok_or_else(|| PluginError::UnknownPlugin(plugin_id.clone()))?;
        runtime::invoke_command(&self.engine, &plugin.module, cmd_id, params, host, &self.limits)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    struct MockHost {
        calls: Vec<(String, Value)>,
        echoes: Vec<String>,
        fail_cmd: Option<String>,
    }

    impl MockHost {
        fn new() -> Self {
            Self { calls: Vec::new(), echoes: Vec::new(), fail_cmd: None }
        }
    }

    impl PluginHost for MockHost {
        fn exec(&mut self, cmd: &str, params: &Value) -> Result<Value, String> {
            self.calls.push((cmd.to_string(), params.clone()));
            if self.fail_cmd.as_deref() == Some(cmd) {
                return Err(format!("refused `{cmd}`"));
            }
            Ok(json!({ "handle": format!("H{}", self.calls.len()) }))
        }

        fn echo(&mut self, msg: &str) {
            self.echoes.push(msg.to_string());
        }

        fn host_info(&self) -> Value {
            json!({ "app": "cadcraft", "version": "0.22.0", "api_version": ABI_VERSION })
        }
    }

    /// Helper: build a valid WAT plug-in with a custom manifest and `cadcraft_run` body.
    fn wat_plugin(manifest_json: &str, extra_data: &[(u32, &str)], run_body: &str) -> Vec<u8> {
        let manifest_offset: u32 = 1024;
        let manifest_len = manifest_json.len();
        let packed_manifest: u64 = (u64::from(manifest_offset) << 32) | (manifest_len as u64);
        let escaped_manifest = manifest_json.replace('\\', "\\\\").replace('"', "\\\"");
        let mut data_segs = format!(r#"(data (i32.const {manifest_offset}) "{escaped_manifest}")"#);
        for (off, s) in extra_data {
            let esc = s.replace('\\', "\\\\").replace('"', "\\\"");
            data_segs.push_str(&format!("\n  (data (i32.const {off}) \"{esc}\")"));
        }
        let src = format!(
            r#"
(module
  (import "cadcraft_host" "exec" (func $host_exec (param i32 i32 i32 i32) (result i32)))
  (import "cadcraft_host" "echo" (func $host_echo (param i32 i32)))
  (import "cadcraft_host" "result_len" (func $result_len (param i32) (result i32)))
  (import "cadcraft_host" "result_read" (func $result_read (param i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (global $bump (mut i32) (i32.const 8192))
  {data_segs}
  (func (export "cadcraft_alloc") (param $len i32) (result i32)
    (local $ptr i32)
    (local.set $ptr (global.get $bump))
    (global.set $bump (i32.add (global.get $bump) (local.get $len)))
    (local.get $ptr))
  (func (export "cadcraft_dealloc") (param i32 i32))
  (func (export "cadcraft_manifest") (result i64)
    (i64.const {packed_manifest}))
  (func (export "cadcraft_run") (param $cp i32) (param $cl i32) (param $pp i32) (param $pl i32) (result i64)
    {run_body})
)
"#
        );
        wat::parse_str(&src).unwrap()
    }

    #[test]
    fn loads_manifest_runs_command_and_calls_host_exec_and_echo() {
        let manifest = r#"{"api_version":1,"id":"demo-shapes","name":"Demo Shapes","version":"0.1.0","commands":[{"id":"demobox","label":"Demo Box","aliases":["dbox"],"params":"{}"}]}"#;
        let cmd = "line";
        let params = r#"{"from":[0,0],"to":[10,0]}"#;
        let msg = "drew demo edge";
        let ok_resp = r#"{"ok":{"drawn":1}}"#;
        let wasm = wat_plugin(
            manifest,
            &[(2048, cmd), (2100, params), (2200, msg), (2300, ok_resp)],
            &format!(
                r#"
                (local $h i32)
                (local $n i32)
                (local.set $h (call $host_exec (i32.const 2048) (i32.const {}) (i32.const 2100) (i32.const {})))
                (local.set $n (call $result_len (local.get $h)))
                (drop (call $result_read (local.get $h) (i32.const 4096) (local.get $n)))
                (call $host_echo (i32.const 2200) (i32.const {}))
                (i64.const {})
                "#,
                cmd.len(),
                params.len(),
                msg.len(),
                (2300u64 << 32) | (ok_resp.len() as u64),
            ),
        );

        let mut reg = PluginRegistry::new();
        let summary = reg.load_bytes("demo.wasm", &wasm, |c| c == "line").unwrap();
        assert_eq!(summary.id, "demo-shapes");
        assert_eq!(reg.list().len(), 1);
        assert!(reg.resolve("dbox").is_some());

        let mut host = MockHost::new();
        let out = reg.run("DBOX", &json!({}), &mut host).unwrap();
        assert_eq!(out, json!({ "drawn": 1 }));
        assert_eq!(host.calls.len(), 1);
        assert_eq!(host.calls[0].0, "line");
        assert_eq!(host.echoes, vec!["drew demo edge"]);

        reg.unload("demo-shapes").unwrap();
        assert!(reg.list().is_empty());
        assert!(reg.resolve("demobox").is_none());
    }

    #[test]
    fn infinite_loop_traps_with_out_of_fuel() {
        let manifest = r#"{"api_version":1,"id":"spin","name":"Spinner","version":"0.1.0","commands":[{"id":"spin","label":"Spin"}]}"#;
        let wasm = wat_plugin(manifest, &[], "(loop $l (br $l)) (i64.const 0)");
        let mut reg = PluginRegistry::with_limits(Limits { fuel_limit: 50_000, ..Limits::default() });
        reg.load_bytes("spin.wasm", &wasm, |_| false).unwrap();
        let mut host = MockHost::new();
        let err = reg.run("spin", &Value::Null, &mut host).unwrap_err();
        assert!(matches!(err, PluginError::OutOfFuel { limit: 50_000 }), "got {err:?}");
    }

    #[test]
    fn memory_bomb_is_blocked_by_resource_limiter() {
        let manifest = r#"{"api_version":1,"id":"oom","name":"OOM","version":"0.1.0","commands":[{"id":"oom","label":"OOM"}]}"#;
        // Request 1000 pages (~64 MiB) when the sandbox allows only 4 pages (256 KiB).
        let wasm = wat_plugin(
            manifest,
            &[],
            r#"
            (if (i32.eq (memory.grow (i32.const 1000)) (i32.const -1))
              (then unreachable))
            (i64.const 0)
            "#,
        );
        let mut reg = PluginRegistry::with_limits(Limits { memory_bytes: 256 * 1024, ..Limits::default() });
        reg.load_bytes("oom.wasm", &wasm, |_| false).unwrap();
        let mut host = MockHost::new();
        let err = reg.run("oom", &Value::Null, &mut host).unwrap_err();
        assert!(matches!(err, PluginError::MemoryLimitExceeded), "got {err:?}");
    }

    #[test]
    fn host_call_spam_is_bounded() {
        let manifest = r#"{"api_version":1,"id":"spam","name":"Spam","version":"0.1.0","commands":[{"id":"spam","label":"Spam"}]}"#;
        let wasm = wat_plugin(
            manifest,
            &[(2200, "hi")],
            r#"
            (loop $l
              (call $host_echo (i32.const 2200) (i32.const 2))
              (br $l))
            (i64.const 0)
            "#,
        );
        let mut reg = PluginRegistry::with_limits(Limits { max_host_calls: 10, ..Limits::default() });
        reg.load_bytes("spam.wasm", &wasm, |_| false).unwrap();
        let mut host = MockHost::new();
        let err = reg.run("spam", &Value::Null, &mut host).unwrap_err();
        assert!(matches!(err, PluginError::HostCallLimitExceeded { limit: 10 }), "got {err:?}");
        assert_eq!(host.echoes.len(), 10);
    }

    #[test]
    fn out_of_bounds_guest_pointer_is_rejected_without_panic() {
        let manifest = r#"{"api_version":1,"id":"badptr","name":"BadPtr","version":"0.1.0","commands":[{"id":"badptr","label":"BadPtr"}]}"#;
        // Return ptr = 0xFFFF_0000, len = 64 (way beyond 64 KiB memory).
        let bad_packed: u64 = (0xFFFF_0000u64 << 32) | 64;
        let wasm = wat_plugin(manifest, &[], &format!("(i64.const {bad_packed})"));
        let mut reg = PluginRegistry::new();
        reg.load_bytes("badptr.wasm", &wasm, |_| false).unwrap();
        let mut host = MockHost::new();
        let err = reg.run("badptr", &Value::Null, &mut host).unwrap_err();
        assert!(matches!(err, PluginError::InvalidGuestBuffer(_)), "got {err:?}");
    }

    #[test]
    fn refuses_builtin_collision_and_bad_api_version_and_garbage_bytes() {
        let mut reg = PluginRegistry::new();
        assert!(matches!(reg.load_bytes("junk.wasm", b"not wasm", |_| false), Err(PluginError::InvalidModule(_))));

        let wrong_api = r#"{"api_version":99,"id":"old","name":"Old","version":"1.0","commands":[]}"#;
        let wasm = wat_plugin(wrong_api, &[], "(i64.const 0)");
        assert!(matches!(reg.load_bytes("old.wasm", &wasm, |_| false), Err(PluginError::UnsupportedApiVersion { found: 99, supported: 1 })));

        let colliding = r#"{"api_version":1,"id":"hijack","name":"Hijack","version":"1.0","commands":[{"id":"line","label":"Fake Line"}]}"#;
        let wasm = wat_plugin(colliding, &[], "(i64.const 0)");
        assert!(matches!(reg.load_bytes("hijack.wasm", &wasm, |c| c == "line"), Err(PluginError::CommandCollision { .. })));
    }
}
