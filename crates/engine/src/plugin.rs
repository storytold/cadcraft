//! Session integration for sandboxed WebAssembly plug-ins ([`cadcraft_plugin`]).
//!
//! Plug-in commands run through [`Session::execute`] and [`Session::start`] alongside built-in
//! commands and AutoLISP `c:` functions:
//! - Every drawing mutation made by a plug-in invocation commits as one atomic undo step.
//! - Any trap, fuel exhaustion, memory-limit failure or returned error rolls the drawing back to
//!   its pre-command snapshot.
//! - Plug-ins cannot recursively load/unload plug-ins or escape into LISP/scripts, and commands
//!   declared `readonly` cannot invoke mutating host commands.

use std::sync::Arc;

use cadcraft_plugin::{PluginCommandSpec, PluginError, PluginHost, PluginRegistry, PluginSummary};
use serde_json::{Value, json};

use crate::{EngineError, Result, Session, Snapshot, cmd, find_command};

/// Host commands a running WebAssembly plug-in is never allowed to invoke.
const FORBIDDEN_HOST_COMMANDS: &[&str] = &["pluginload", "pluginunload", "appload", "lisp", "script"];

struct SessionPluginHost<'a> {
    session: &'a mut Session,
    readonly: bool,
}

impl PluginHost for SessionPluginHost<'_> {
    fn exec(&mut self, command: &str, params: &Value) -> std::result::Result<Value, String> {
        let lower = command.trim().to_ascii_lowercase();
        let resolved = cmd::resolve_alias(&lower);
        if FORBIDDEN_HOST_COMMANDS.contains(&resolved.as_str()) {
            return Err(format!("plugin cannot invoke `{resolved}`"));
        }
        let spec = find_command(&resolved).ok_or_else(|| format!("unknown command `{command}`"))?;
        if self.readonly && spec.undoable {
            return Err(format!("readonly plugin command cannot invoke mutating command `{}`", spec.id));
        }
        self.session.execute(spec.id, params).map_err(|e| e.to_string())
    }

    fn echo(&mut self, msg: &str) {
        self.session.echo(msg);
    }

    fn host_info(&self) -> Value {
        json!({
            "app": "cadcraft",
            "version": crate::build_version(),
            "api_version": cadcraft_plugin::ABI_VERSION,
        })
    }
}

fn map_plugin_error(cmd: &str, err: PluginError) -> EngineError {
    match err {
        PluginError::UnknownCommand(c) => EngineError::UnknownCommand(c),
        PluginError::InvalidModule(_)
        | PluginError::InvalidManifest(_)
        | PluginError::UnsupportedApiVersion { .. }
        | PluginError::DuplicatePlugin(_)
        | PluginError::UnknownPlugin(_)
        | PluginError::CommandCollision { .. }
        | PluginError::ModuleTooLarge { .. }
        | PluginError::TooManyPlugins { .. } => EngineError::BadParams { cmd: cmd.into(), msg: err.to_string() },
        other => EngineError::Other(other.to_string()),
    }
}

impl Session {
    /// Load a compiled `.wasm` plug-in module into this session.
    pub fn plugin_load_bytes(&mut self, source: &str, bytes: &[u8]) -> Result<PluginSummary> {
        if self.in_plugin {
            return Err(EngineError::Disabled("pluginload".into(), "cannot load plugins from inside a plugin".into()));
        }
        self.plugins
            .load_bytes(source, bytes, |name| find_command(name).is_some() || find_command(&cmd::resolve_alias(name)).is_some())
            .map_err(|e| map_plugin_error("pluginload", e))
    }

    /// Unload a plug-in by manifest id.
    pub fn plugin_unload(&mut self, id: &str) -> Result<PluginSummary> {
        if self.in_plugin {
            return Err(EngineError::Disabled("pluginunload".into(), "cannot unload plugins from inside a plugin".into()));
        }
        self.plugins.unload(id).map_err(|e| map_plugin_error("pluginunload", e))
    }

    /// List all loaded WebAssembly plug-ins in this session.
    pub fn plugin_list(&self) -> Vec<PluginSummary> {
        self.plugins.list()
    }

    /// Resolve a plug-in command name or alias to its canonical command id.
    pub(crate) fn plugin_command_id(&self, name: &str) -> Option<String> {
        self.plugins.resolve(name).map(|(_, spec)| spec.id.clone())
    }

    /// Resolve a plug-in command name or alias to its specification.
    pub(crate) fn plugin_command_spec(&self, name: &str) -> Option<PluginCommandSpec> {
        self.plugins.resolve(name).map(|(_, spec)| spec.clone())
    }

    /// All canonical command names registered by loaded WebAssembly plug-ins.
    pub fn plugin_commands(&self) -> Vec<String> {
        self.plugins.command_names()
    }

    /// Execute a registered plug-in command with atomic single-step undo and rollback on failure.
    pub(crate) fn execute_plugin_command(&mut self, id: &str, params: &Value) -> Result<Value> {
        if self.in_plugin {
            return Err(EngineError::Disabled(id.into(), "plugins cannot invoke other plugins recursively".into()));
        }
        let spec = self.plugin_command_spec(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
        let before = self.state().ok().map(|s| (s.doc.clone(), s.selection.clone(), s.uid));
        let editing = self.state().is_ok_and(|s| s.block_edit.is_some());

        // Move the registry out across the host callback so `SessionPluginHost` can borrow `&mut Session`
        // without `unsafe` or interior mutability, and always restore it before returning.
        let registry: PluginRegistry = std::mem::take(&mut self.plugins);
        self.in_plugin = true;
        let run_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut host = SessionPluginHost { session: self, readonly: spec.readonly };
            registry.run(&spec.id, params, &mut host)
        }));
        self.in_plugin = false;
        self.plugins = registry;

        let result = match run_result {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(err)) => Err(map_plugin_error(&spec.id, err)),
            Err(payload) => Err(EngineError::Internal(spec.id.clone(), crate::guard::message(&*payload))),
        };

        // Any error or trap rolls back every mutation made during the plug-in run.
        if result.is_err() {
            if let Some((doc, sel, uid)) = before
                && let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid)
            {
                st.restore_drawing(doc);
                st.selection = sel;
            }
            return result;
        }

        if self.state().is_ok_and(|s| s.block_edit.is_some()) == editing {
            self.after_command(before.as_ref().map(|b| &b.0), before.as_ref().map(|b| b.2), spec.undoable);
        }
        let result = match (result, &before) {
            (Ok(v), Some((doc, sel, uid))) if spec.undoable => self.refuse_non_finite(Some(*uid), doc, sel, &spec.id).map(|()| v),
            (r, _) => r,
        };
        if result.is_ok()
            && spec.undoable
            && let Some((doc, sel, uid)) = before
            && let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid)
            && !Arc::ptr_eq(&doc, &st.doc)
        {
            st.push_undo(Snapshot { label: spec.label, doc, selection: sel });
            st.revision += 1;
        }
        result
    }
}
