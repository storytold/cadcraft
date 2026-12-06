//! The agent settings of Options › AI Agents, shared by the app and `cadcraft-cli mcp`: the
//! control port agents connect on, the folders they may open from and save to, and what the CLI
//! does while CADCraft is closed. They are kept in [`FILE`] in the settings folder, beside the
//! connection file the app publishes for agents, so the CLI reads them without the app.
//!
//! Only the person changes them, in the Options dialog: the OPTIONS JSON form has no such keys,
//! so an agent can't widen its own folders through a command.

use std::io;
use std::path::Path;
use std::sync::Arc;

pub use craft_control::agents::{AgentSettings, WhenAppClosed};

use crate::file_access::AutomationRoots;

/// The settings file in the settings folder.
pub const FILE: &str = "agent-settings.json";

/// The largest settings file read; the settings are a few short fields.
const MAX_BYTES: usize = 64 * 1024;

/// The agent settings saved in the settings folder `dir`; the defaults when none are saved or the
/// file can't be read (the reason is logged), so neither the app nor the CLI fails over them.
pub fn load(dir: &Path) -> AgentSettings {
    let path = dir.join(FILE);
    match crate::capped_read::read_capped(&path, MAX_BYTES) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            log::warn!("agent settings {}: {e}; using the defaults", path.display());
            AgentSettings::default()
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => AgentSettings::default(),
        Err(e) => {
            log::warn!("agent settings {}: {e}; using the defaults", path.display());
            AgentSettings::default()
        }
    }
}

/// The key of CADCraft's own consent in [`FILE`], beside the shared settings (as PhotoCraft's
/// `integrations.connectAgents`).
pub const CONSENT_KEY: &str = "connectAgents";

/// CADCraft's own consent to agents in the open window, saved in the settings folder `dir`: Options
/// › AI Agents › Let AI agents use this window. It counts only without the suite's `AI-MCP` flag
/// (with it the ArtCraft Launcher's switch decides). Off by default and when the file can't be
/// read, as PhotoCraft's `connectAgents`; a file without the key whose Control Port names a port
/// (1 to 65535) reads as on, as PhotoCraft migrates a saved Control Port, and an explicit value
/// wins. Allow Agent Control off still refuses agents: the link and `cadcraft-cli mcp` check it too.
///
/// Only the person sets it, on the Options tab (`Agents::set_consent` in the UI crate refuses while
/// an agent's request or input runs); no command or OPTIONS key writes [`FILE`].
pub fn consent(dir: &Path) -> bool {
    let Some(saved) =
        crate::capped_read::read_capped(&dir.join(FILE), MAX_BYTES).ok().and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return false;
    };
    match saved.get(CONSENT_KEY) {
        Some(value) => value.as_bool().unwrap_or(false),
        None => saved.get("controlPort").and_then(serde_json::Value::as_u64).is_some_and(|port| (1..=u64::from(u16::MAX)).contains(&port)),
    }
}

/// Saves `settings` in the settings folder `dir` (made if missing), replacing the file whole and
/// keeping the consent saved there ([`consent`]).
pub fn save(dir: &Path, settings: &AgentSettings) -> io::Result<()> {
    write(dir, settings, consent(dir))
}

/// Saves CADCraft's own consent ([`consent`]) in the settings folder `dir`, keeping the settings
/// saved there.
pub fn save_consent(dir: &Path, on: bool) -> io::Result<()> {
    write(dir, &load(dir), on)
}

fn write(dir: &Path, settings: &AgentSettings, consent: bool) -> io::Result<()> {
    let mut value = serde_json::to_value(settings).map_err(io::Error::other)?;
    if let Some(map) = value.as_object_mut() {
        map.insert(CONSENT_KEY.into(), serde_json::Value::Bool(consent));
    }
    let json = serde_json::to_vec_pretty(&value).map_err(io::Error::other)?;
    crate::atomic_write::write_atomic_making_folders(&dir.join(FILE), &json)
}

/// The roots agent requests run in, for the agent folders `read` and `write`. A folder that is
/// missing or can't be opened grants nothing in its direction, and with neither every file is
/// refused: leaving the roots out would confine nothing. The error names the folders that could
/// not be used.
pub fn roots(read: Option<&Path>, write: Option<&Path>) -> (Arc<AutomationRoots>, Option<String>) {
    let mut problems = Vec::new();
    let read = read.filter(|r| AutomationRoots::new(Some(r), None).map_err(|e| problems.push(e)).is_ok());
    let write = write.filter(|w| AutomationRoots::new(None, Some(w)).map_err(|e| problems.push(e)).is_ok());
    let roots = AutomationRoots::new(read, write).ok().flatten().unwrap_or_else(AutomationRoots::none);
    (roots, (!problems.is_empty()).then(|| problems.join("; ")))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::file_access::{check_read, check_write, confine};

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cadcraft-agent-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What the dialog saves is what the CLI reads; a damaged file reads as the defaults.
    #[test]
    fn saved_settings_read_back_and_a_damaged_file_is_the_defaults() {
        let dir = temp("round-trip");
        let mut settings = AgentSettings::default();
        settings.read_root = "/agents/in".into();
        settings.when_app_closed = WhenAppClosed::Headless;
        save(&dir, &settings).unwrap();
        assert_eq!(load(&dir), settings);
        std::fs::write(dir.join(FILE), b"{not json").unwrap();
        assert_eq!(load(&dir), AgentSettings::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The consent is off by default; a Control Port saved without it migrates as on, as in
    /// PhotoCraft, and an explicit value wins over the port.
    #[test]
    fn consent_is_off_by_default_and_a_saved_control_port_migrates() {
        let dir = temp("consent");
        let with = |json: &str| {
            std::fs::write(dir.join(FILE), json).unwrap();
            consent(&dir)
        };
        assert!(!consent(&dir), "no file");
        assert!(!with("{}"));
        assert!(!with(r#"{"controlPort":0}"#));
        assert!(with(r#"{"controlPort":7979}"#), "a saved port from before");
        assert!(!with(r#"{"controlPort":7979,"connectAgents":false}"#), "an explicit choice wins");
        assert!(!with(r#"{"controlPort":70000}"#), "not a usable port");
        save_consent(&dir, true).unwrap();
        let mut settings = load(&dir);
        settings.read_root = "/agents/in".into();
        save(&dir, &settings).unwrap();
        assert!(consent(&dir), "saving the settings keeps it");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Agent folders that can't be used refuse every file instead of confining nothing.
    #[test]
    fn folders_that_cannot_be_used_refuse_every_file() {
        let dir = temp("roots");
        let file = dir.join("plan.dxf");
        let (roots, problem) = roots(Some(&dir.join("missing")), None);
        assert!(problem.is_some());
        confine(Some(&roots), || {
            assert!(check_read(&file).is_err());
            assert!(check_write(&file).is_err());
        });
        let (roots, problem) = super::roots(Some(&dir), Some(&dir.join("gone")));
        assert!(problem.is_some(), "the missing write folder is named");
        confine(Some(&roots), || {
            assert!(check_read(&file).is_ok(), "the usable read folder still applies");
            assert!(check_write(&file).is_err());
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}
