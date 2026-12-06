use std::path::{Path, PathBuf};

use super::args::{McpArgs, McpTarget};
use super::error::{CliError, Result};

/// Serve MCP on stdin and stdout: plain `mcp` against the open window while the person lets agents
/// use CADCraft (the ArtCraft Launcher's switch with the suite's `AI-MCP` flag, Options › AI Agents ›
/// Let AI agents use this window without it), otherwise (and with `--headless`) a headless session held to any
/// roots given; `--connect` against an app's `--control` port.
pub(crate) fn mcp(a: &McpArgs) -> Result {
    let backend: Box<dyn cadcraft_mcp::Backend> = match a.target() {
        McpTarget::Connect { addr, lazy, launch } => {
            let remote = if lazy {
                cadcraft_mcp::Remote::lazy(&addr, launch)
            } else {
                cadcraft_mcp::Remote::connect(&addr).map_err(|source| CliError::McpConnect { addr, source })?
            };
            // Once the bridge serves: a failed start says only why it failed.
            eprintln!(
                "cadcraft-cli: `mcp --connect` is deprecated and goes in a later release; plain `cadcraft-cli mcp` finds the open CADCraft window while agents may use it (Options › AI Agents)"
            );
            Box::new(remote)
        }
        McpTarget::Live { read_root, write_root, when_closed } => {
            match config_dir(a.settings.config_dir.as_deref()) {
                Some(dir) => {
                    // Roots that can't be opened stop the server now, as they do headless.
                    headless(read_root.as_deref(), write_root.as_deref())?;
                    let mut cfg = cadcraft_mcp::LiveConfig::new(dir);
                    cfg.when_closed = when_closed;
                    cfg.read_root = read_root.map(PathBuf::from);
                    cfg.write_root = write_root.map(PathBuf::from);
                    cfg.launch = std::env::current_exe().ok().and_then(|cli| cadcraft_mcp::live::launcher(&cli));
                    Box::new(cadcraft_mcp::Live::new(cfg))
                }
                // Without a settings folder there is no connection to find: agents work without a window.
                None => headless(read_root.as_deref(), write_root.as_deref())?,
            }
        }
        McpTarget::Headless { read_root, write_root } => headless(read_root.as_deref(), write_root.as_deref())?,
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    cadcraft_mcp::Server::new(backend).serve(stdin.lock(), stdout.lock())?;
    Ok(())
}

/// A headless session held to the roots given, if any.
fn headless(read_root: Option<&str>, write_root: Option<&str>) -> Result<Box<dyn cadcraft_mcp::Backend>> {
    let roots =
        cadcraft_engine::file_access::AutomationRoots::new(read_root.map(Path::new), write_root.map(Path::new)).map_err(CliError::AutomationRoots)?;
    Ok(Box::new(cadcraft_mcp::Headless::default().with_automation_roots(roots)))
}

/// The app's settings folder, where it publishes the agent connection: `--config-dir` or
/// `CADCRAFT_CONFIG_DIR` (`given`; blank: none), else a portable copy's `CADCraftData` beside the
/// CLI, else the platform's, as the app resolves it.
fn config_dir(given: Option<&Path>) -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    config_dir_from(given, exe_dir.as_deref(), |k| std::env::var_os(k))
}

/// [`config_dir`] with the CLI in `exe_dir` and `var` looking the platform's variables up.
fn config_dir_from(given: Option<&Path>, exe_dir: Option<&Path>, var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    match given {
        Some(dir) if dir.to_str().is_some_and(|d| d.trim().is_empty()) => None,
        Some(dir) => Some(dir.to_path_buf()),
        None => match exe_dir.filter(|d| d.join("portable.txt").is_file()) {
            Some(exe) => Some(exe.join("CADCraftData")),
            None => cadcraft_engine::settings_dir::platform(var),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    /// The CLI looks for the connection where the app publishes it: `--config-dir` (or its
    /// variable), a portable copy's folder beside it, or the platform's.
    #[test]
    fn the_settings_folder_is_the_apps() {
        let exe = std::env::temp_dir().join(format!("cadcraft-cli-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&exe);
        std::fs::create_dir_all(&exe).unwrap();
        let none = |_: &str| None::<OsString>;
        let given = Path::new("/private/cc");
        assert_eq!(config_dir_from(Some(given), Some(&exe), none), Some(given.to_path_buf()));
        assert_eq!(config_dir_from(Some(Path::new(" ")), Some(&exe), none), None);
        assert_eq!(config_dir_from(None, Some(&exe), none), cadcraft_engine::settings_dir::platform(none));
        std::fs::write(exe.join("portable.txt"), b"").unwrap();
        assert_eq!(config_dir_from(None, Some(&exe), none), Some(exe.join("CADCraftData")));
        assert_eq!(config_dir_from(Some(given), Some(&exe), none), Some(given.to_path_buf()), "the folder given wins");
        std::fs::remove_dir_all(exe).unwrap();
    }
}
