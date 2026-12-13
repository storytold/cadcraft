//! Plug-in manifest schema and validation.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{ABI_VERSION, MAX_COMMANDS_PER_PLUGIN, PluginError};

/// Maximum aliases one plug-in command may declare.
const MAX_ALIASES_PER_COMMAND: usize = 8;
/// Maximum byte length of a plug-in id, command id, alias, name or version.
const MAX_IDENT_BYTES: usize = 64;
/// Maximum byte length of a command's description or parameter summary.
const MAX_DOC_BYTES: usize = 512;

/// Metadata returned by a plug-in's `cadcraft_manifest` export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Host ABI version the plug-in targets (must match [`ABI_VERSION`]).
    pub api_version: u32,
    /// Stable lowercase identifier (ASCII letters, digits, `-`, `_`, `.`).
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Plug-in version string.
    pub version: String,
    /// Optional short description.
    #[serde(default)]
    pub description: String,
    /// Commands this plug-in registers with the host.
    #[serde(default)]
    pub commands: Vec<PluginCommandSpec>,
}

/// One command exported by a plug-in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCommandSpec {
    /// Lowercase command identifier (ASCII letters, digits, `-`, `_`, `.`).
    pub id: String,
    /// Human-readable label shown in undo history and plug-in listings.
    pub label: String,
    /// Optional short aliases (lowercase).
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Optional parameter documentation string.
    #[serde(default)]
    pub params: String,
    /// Whether this command records a single undo step (default: `true`).
    #[serde(default = "default_true")]
    pub undoable: bool,
    /// Whether this command only queries the drawing without mutating it.
    #[serde(default)]
    pub readonly: bool,
}

fn default_true() -> bool {
    true
}

fn valid_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_IDENT_BYTES
        && s.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'))
}

fn valid_text(s: &str, max: usize, allow_empty: bool) -> bool {
    (allow_empty || !s.trim().is_empty()) && s.len() <= max && !s.chars().any(char::is_control)
}

/// Validate a parsed manifest before registering the plug-in.
pub(crate) fn validate_manifest(m: &PluginManifest) -> Result<(), PluginError> {
    if m.api_version != ABI_VERSION {
        return Err(PluginError::UnsupportedApiVersion { found: m.api_version, supported: ABI_VERSION });
    }
    if !valid_ident(&m.id) {
        return Err(PluginError::InvalidManifest(format!("invalid plugin id `{}`", m.id)));
    }
    if !valid_text(&m.name, MAX_IDENT_BYTES, false) {
        return Err(PluginError::InvalidManifest("plugin `name` must be non-empty plain text".into()));
    }
    if !valid_text(&m.version, MAX_IDENT_BYTES, false) {
        return Err(PluginError::InvalidManifest("plugin `version` must be non-empty plain text".into()));
    }
    if !valid_text(&m.description, MAX_DOC_BYTES, true) {
        return Err(PluginError::InvalidManifest("plugin `description` is too long or contains control characters".into()));
    }
    if m.commands.len() > MAX_COMMANDS_PER_PLUGIN {
        return Err(PluginError::InvalidManifest(format!("plugin declares {} commands (max {MAX_COMMANDS_PER_PLUGIN})", m.commands.len())));
    }
    let mut seen = BTreeSet::new();
    for cmd in &m.commands {
        validate_command(cmd, &mut seen)?;
    }
    Ok(())
}

fn validate_command(cmd: &PluginCommandSpec, seen: &mut BTreeSet<String>) -> Result<(), PluginError> {
    if !valid_ident(&cmd.id) {
        return Err(PluginError::InvalidManifest(format!("invalid command id `{}`", cmd.id)));
    }
    if !seen.insert(cmd.id.clone()) {
        return Err(PluginError::InvalidManifest(format!("duplicate command id `{}` in manifest", cmd.id)));
    }
    if !valid_text(&cmd.label, MAX_IDENT_BYTES, false) {
        return Err(PluginError::InvalidManifest(format!("command `{}` must have a plain-text label", cmd.id)));
    }
    if !valid_text(&cmd.params, MAX_DOC_BYTES, true) {
        return Err(PluginError::InvalidManifest(format!("command `{}` params doc is invalid", cmd.id)));
    }
    if cmd.aliases.len() > MAX_ALIASES_PER_COMMAND {
        return Err(PluginError::InvalidManifest(format!("command `{}` has {} aliases (max {MAX_ALIASES_PER_COMMAND})", cmd.id, cmd.aliases.len())));
    }
    for alias in &cmd.aliases {
        if !valid_ident(alias) {
            return Err(PluginError::InvalidManifest(format!("invalid alias `{alias}` on command `{}`", cmd.id)));
        }
        if !seen.insert(alias.clone()) {
            return Err(PluginError::InvalidManifest(format!("duplicate alias `{alias}` in manifest")));
        }
    }
    Ok(())
}
