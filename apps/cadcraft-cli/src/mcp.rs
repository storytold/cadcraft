use std::path::{Path, PathBuf};

use super::args::{McpArgs, McpTarget};
use super::error::{CliError, Result};

/// Serve MCP on stdin and stdout: plain `mcp` against the open window while the ArtCraft Launcher
/// lets agents use CADCraft, otherwise (and with `--headless`) a headless session held to any roots
/// given; `--connect` against an app's `--control` port.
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
                "cadcraft-cli: `mcp --connect` is deprecated and goes in a later release; plain `cadcraft-cli mcp` finds the open CADCraft window while ArtCraft Launcher › Settings › AI agents lets agents use it"
            );
            Box::new(remote)
        }
        McpTarget::Live { read_root, write_root, when_closed } => match config_dir().filter(|_| cadcraft_mcp::live::mcp_flag()) {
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
            // Without the suite's flag (or a settings folder) agents work without a window, as before.
            None => headless(read_root.as_deref(), write_root.as_deref())?,
        },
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

/// The app's settings folder, where it publishes the agent connection: `CADCRAFT_CONFIG_DIR` (blank:
/// none), else a portable copy's `CADCraftData` beside the CLI, else the platform's, as the app
/// resolves it.
fn config_dir() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    config_dir_from(|k| std::env::var_os(k), exe_dir.as_deref())
}

/// [`config_dir`] with `var` looking a variable up and the CLI in `exe_dir`.
fn config_dir_from(var: impl Fn(&str) -> Option<std::ffi::OsString>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    match var("CADCRAFT_CONFIG_DIR") {
        Some(dir) if dir.to_str().is_some_and(|d| d.trim().is_empty()) => None,
        Some(dir) => Some(PathBuf::from(dir)),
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

    /// The CLI looks for the connection where the app publishes it: the variable, a portable copy's
    /// folder beside it, or the platform's.
    #[test]
    fn the_settings_folder_is_the_apps() {
        let exe = std::env::temp_dir().join(format!("cadcraft-cli-portable-{}", std::process::id()));
        std::fs::create_dir_all(&exe).unwrap();
        let none = |_: &str| None::<OsString>;
        let set = |k: &str| (k == "CADCRAFT_CONFIG_DIR").then(|| OsString::from("/private/cc"));
        let blank = |k: &str| (k == "CADCRAFT_CONFIG_DIR").then(|| OsString::from(" "));
        assert_eq!(config_dir_from(set, Some(&exe)), Some(PathBuf::from("/private/cc")));
        assert_eq!(config_dir_from(blank, Some(&exe)), None);
        assert_eq!(config_dir_from(none, Some(&exe)), cadcraft_engine::settings_dir::platform(none));
        std::fs::write(exe.join("portable.txt"), b"").unwrap();
        assert_eq!(config_dir_from(none, Some(&exe)), Some(exe.join("CADCraftData")));
        std::fs::remove_dir_all(exe).unwrap();
    }
}
