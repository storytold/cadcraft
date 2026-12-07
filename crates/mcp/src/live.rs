//! Plain `cadcraft-cli mcp`: tools go to the open CADCraft window while the person lets agents use
//! it, found through the connection file the app publishes in its settings folder, and otherwise to
//! a session without a window, as `mcp` always did (`--headless` forces that). With the suite's
//! `AI-MCP` flag the ArtCraft Launcher's switch lets agents in; without it Options › AI Agents › Let
//! AI agents use this window ([`agent_settings::consent`]). The file is read again on every tool call, so
//! the app may start, quit or move to another port while the MCP client stays connected; the
//! client's configuration holds no port and no token.
//!
//! While agents may use the app but it is closed, Options › AI Agents › When CADCraft is closed (or
//! `--when-closed`) decides: start the app and wait for it, work without a window, or an error that
//! says what to do. A session that went headless stays headless for the rest of the MCP session, so
//! the drawing doesn't move under the agent.
//!
//! The lookup is the framework's, shared by every Craft app ([`craft_control::agents::Live`]); this
//! module supplies CADCraft's parts: where its settings are, its window client
//! ([`Remote::signed_in`]) and its headless session ([`Headless`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cadcraft_engine::agent_settings;
use cadcraft_engine::file_access::AutomationRoots;
use craft_control::agents::{self, AgentFolders, Consent, HeadlessFolders, Route, Window};
use serde_json::{Value, json};

pub use craft_control::agents::{LAUNCH_TIMEOUT, LaunchFn, WhenAppClosed, mcp_flag};

use crate::backend::{Backend, Headless, Remote};

/// The id the ArtCraft Launcher's app list names CADCraft by (its catalog id).
pub const LAUNCHER_APP_ID: &str = "cadcraft";
/// The app's name in the lookup's messages and in its default agent folder,
/// `Documents/ArtCraft/Agents/CADCraft`.
pub const APP_NAME: &str = "CADCraft";
/// The desktop app's file name beside the CLI (without `.exe`).
const APP_EXE: &str = "cadcraft";

/// Whether agents may use the open window now, with the app's settings in `dir`: with the suite's
/// `AI-MCP` flag, the ArtCraft Launcher's switch; without it, CADCraft's own consent saved there
/// ([`agent_settings::consent`]).
pub fn agents_allowed_now(dir: &Path) -> bool {
    agents::agents_allowed(agents::mcp_flag(), agents::launcher_allows(LAUNCHER_APP_ID), agent_settings::consent(dir))
}

/// The default agent folder, `Documents/ArtCraft/Agents/CADCraft`.
pub fn default_folder() -> Option<PathBuf> {
    agents::default_folder(APP_NAME)
}

/// The folders the open window holds agent requests to: Options › AI Agents' folders, the default
/// agent folder for an empty one (made when used). The app uses the same.
pub fn window_folders(settings: &agent_settings::AgentSettings, default: Option<&Path>) -> AgentFolders {
    settings.folders_with(default)
}

/// The `agent_folders` tool's answer: the folders, and whether files outside them are refused.
pub fn folders_reply(folders: &AgentFolders, confined: bool) -> Value {
    let mut answer = agents::folders_answer(folders);
    answer["confined"] = json!(confined);
    if !confined {
        answer["note"] = json!("This session is not held to folders: keep to the files the person gave you.");
    }
    answer
}

/// [`folders_reply`] for a session held to `roots`. The answer names one folder each way
/// (`read_folder`, `write_folder`); where the session has several of a kind, `read_folders` or
/// `write_folders` lists them all, in the order given, so the agent knows of every one.
pub fn roots_reply(folders: &AgentFolders, roots: Option<&AutomationRoots>, confined: bool) -> Value {
    let mut answer = folders_reply(folders, confined);
    let all = |list: &[PathBuf]| json!(list.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>());
    if let Some(roots) = roots {
        if roots.read_roots().len() > 1 {
            answer["read_folders"] = all(roots.read_roots());
        }
        if roots.write_roots().len() > 1 {
            answer["write_folders"] = all(roots.write_roots());
        }
    }
    answer
}

/// What [`Live`] needs from the CLI.
pub struct LiveConfig {
    /// The app's settings folder: its connection file, token file and agent settings.
    pub config_dir: PathBuf,
    /// Overrides the app's closed-app choice (`--when-closed`).
    pub when_closed: Option<WhenAppClosed>,
    /// The CLI's `--automation-read-root` and `--automation-write-root`, each in the order given.
    pub read_roots: Vec<PathBuf>,
    pub write_roots: Vec<PathBuf>,
    /// Starts the app; `None` when this install can't (no app beside the CLI).
    pub launch: Option<LaunchFn>,
    pub launch_timeout: Duration,
    /// Whether the person lets agents use the open app, given its settings folder
    /// ([`agents_allowed_now`]); tests replace it.
    pub allowed: fn(&Path) -> bool,
    /// The default agent folder for an empty folder setting ([`default_folder`]); tests replace it.
    pub default_folder: Option<PathBuf>,
}

impl LiveConfig {
    /// The lookup for the app with its settings in `config_dir`.
    pub fn new(config_dir: PathBuf) -> Self {
        LiveConfig {
            config_dir,
            when_closed: None,
            read_roots: Vec::new(),
            write_roots: Vec::new(),
            launch: None,
            launch_timeout: LAUNCH_TIMEOUT,
            allowed: agents_allowed_now,
            default_folder: default_folder(),
        }
    }
}

/// A session without a window and the folders it is held to.
struct HeadlessSession {
    backend: Headless,
    folders: AgentFolders,
    /// Every folder it is held to; `None` when it is held to none.
    roots: Option<Arc<AutomationRoots>>,
    confined: bool,
}

type Shared = agents::Live<Arc<Mutex<Remote>>, Arc<Mutex<HeadlessSession>>>;

/// The backend of plain `cadcraft-cli mcp`: each call goes where
/// [`craft_control::agents::Live::resolve`] says.
pub struct Live {
    shared: Shared,
    config_dir: PathBuf,
    default_folder: Option<PathBuf>,
    allowed: fn(&Path) -> bool,
}

impl Live {
    /// The lookup with `cfg`; nothing is looked up until the first call.
    pub fn new(cfg: LiveConfig) -> Self {
        let LiveConfig { config_dir, when_closed, read_roots, write_roots, launch, launch_timeout, allowed, default_folder } = cfg;
        let consent = move |dir: &Path| Consent::new(allowed(dir), agent_settings::load(dir));
        let connect = |w: &Window| Remote::signed_in(&w.addr(), w.token.clone()).map(|r| Arc::new(Mutex::new(r))).map_err(|e| e.to_string());
        // The framework's lookup takes every read root and one write root. The first write root
        // goes through it, and the session adds the others where the lookup chose that one.
        let mut write_roots = write_roots.into_iter();
        let first_write = write_roots.next();
        let more_write: Vec<PathBuf> = write_roots.collect();
        let command_write = first_write.clone();
        let settings_dir = config_dir.clone();
        let headless = move |folders: &HeadlessFolders| {
            headless_session(folders, command_write.as_deref(), &more_write, allowed(&settings_dir)).map(|h| Arc::new(Mutex::new(h)))
        };
        let mut shared = agents::LiveConfig::new(APP_NAME, config_dir.clone(), consent, connect, headless);
        shared.when_closed = when_closed;
        shared.read_roots = read_roots;
        shared.write_root = first_write;
        shared.launch = launch;
        shared.launch_timeout = launch_timeout;
        shared.default_folder = default_folder.clone();
        Live { shared: agents::Live::new(shared), config_dir, default_folder, allowed }
    }
}

/// The headless session for `folders`. Without folders it is held to none, as `mcp` always was,
/// unless agents are `allowed`: then the folders are the app's agent folders, and having none
/// (the default folder couldn't be made) refuses every file rather than none.
///
/// `folders` holds every read folder and one write folder. Where that write folder is the
/// command's first write root (`command_write`), the command's further write roots (`more_write`)
/// come with it; the app's own write folder stands alone.
fn headless_session(
    folders: &HeadlessFolders,
    command_write: Option<&Path>,
    more_write: &[PathBuf],
    allowed: bool,
) -> Result<HeadlessSession, String> {
    let mut write: Vec<&Path> = folders.write.as_deref().into_iter().collect();
    if folders.write.is_some() && folders.write.as_deref() == command_write {
        write.extend(more_write.iter().map(PathBuf::as_path));
    }
    let roots = match AutomationRoots::with_roots(&folders.read, &write)? {
        Some(roots) => Some(roots),
        None if allowed => Some(AutomationRoots::none()),
        None => None,
    };
    // The answer names one folder each way, the first; `roots` holds them all.
    let mut shown = AgentFolders::default();
    shown.read = folders.read.first().cloned();
    shown.write = folders.write.clone();
    Ok(HeadlessSession { confined: roots.is_some(), backend: Headless::default().with_automation_roots(roots.clone()), folders: shown, roots })
}

impl Backend for Live {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match self.shared.resolve()? {
            Route::Window(window) => window.lock().unwrap_or_else(PoisonError::into_inner).call(method, params),
            Route::Headless(session) => session.lock().unwrap_or_else(PoisonError::into_inner).backend.call(method, params),
        }
    }
    /// A window may answer while agents are allowed and the session hasn't gone headless.
    fn has_ui(&self) -> bool {
        match self.shared.current() {
            Some(Route::Window(_)) => true,
            Some(Route::Headless(_)) => false,
            None => (self.allowed)(&self.config_dir),
        }
    }
    fn describe(&self) -> String {
        match self.shared.current() {
            Some(Route::Window(window)) => window.lock().unwrap_or_else(PoisonError::into_inner).describe(),
            Some(Route::Headless(session)) => session.lock().unwrap_or_else(PoisonError::into_inner).backend.describe(),
            None => "the open CADCraft window while agents may use it, otherwise a headless session".into(),
        }
    }
    fn agent_folders(&mut self) -> Result<Value, String> {
        match self.shared.resolve()? {
            Route::Window(_) => {
                let settings = agent_settings::load(&self.config_dir);
                Ok(folders_reply(&window_folders(&settings, self.default_folder.as_deref()), true))
            }
            Route::Headless(session) => {
                let session = session.lock().unwrap_or_else(PoisonError::into_inner);
                Ok(roots_reply(&session.folders, session.roots.as_deref(), session.confined))
            }
        }
    }
}

/// How to start the desktop app that ships with the CLI at `cli` (detached, with no standard
/// streams: the CLI's carry the MCP protocol, and the app must outlive the MCP client).
pub fn launcher(cli: &Path) -> Option<LaunchFn> {
    agents::launcher(cli, APP_EXE)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use craft_automation::security::{AuthStep, ServerHandshake};
    use craft_control::agents::{Connection, TOKEN_FILE, write_connection};
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cadcraft-live-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A stand-in for the window's agent server (`craft_automation::server`): the challenge
    /// handshake with `token`, then every request answered `{"window": true}`. Returns the port and
    /// every line it read.
    fn agent_server(token: &'static str) -> (u16, Arc<Mutex<Vec<Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { continue };
                let log = Arc::clone(&log);
                std::thread::spawn(move || {
                    let mut out = conn.try_clone().unwrap();
                    let mut handshake = ServerHandshake::new();
                    let mut signed_in = false;
                    for line in BufReader::new(conn).lines() {
                        let Ok(line) = line else { return };
                        let req: Value = serde_json::from_str(&line).unwrap();
                        log.lock().unwrap().push(req.clone());
                        let reply = if signed_in {
                            json!({"id": req["id"], "ok": true, "result": {"window": true}})
                        } else {
                            let (reply, step) = handshake.reply(&line, token);
                            signed_in = step == AuthStep::Authenticated;
                            if step == AuthStep::Rejected {
                                let _ = writeln!(out, "{reply}");
                                return;
                            }
                            reply
                        };
                        if writeln!(out, "{reply}").is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (port, seen)
    }

    /// Publish a window on `port` in `dir` with `token` in its token file, as the app's link does.
    fn publish(dir: &Path, port: u16, token: &str) {
        let token_file = dir.join(TOKEN_FILE);
        std::fs::write(&token_file, token).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&token_file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        write_connection(dir, &Connection::new(port, token_file, "CADCraft test")).unwrap();
    }

    fn live(dir: &Path, allowed: fn(&Path) -> bool, when_closed: Option<WhenAppClosed>) -> Live {
        let mut cfg = LiveConfig::new(dir.to_path_buf());
        cfg.allowed = allowed;
        cfg.when_closed = when_closed;
        cfg.default_folder = Some(dir.join("Agents"));
        Live::new(cfg)
    }

    /// With the window published, calls go to it after the challenge handshake, and nothing sent
    /// carries the token.
    #[test]
    fn live_calls_go_to_the_open_window_while_the_switch_allows() {
        let dir = temp("window");
        let (port, seen) = agent_server(TOKEN);
        publish(&dir, port, TOKEN);
        let mut live = live(&dir, |_| true, None);
        assert_eq!(live.call("ping", json!({})), Ok(json!({"window": true})));
        assert_eq!(live.call("drawing.inspect", json!({})), Ok(json!({"window": true})));
        assert!(live.has_ui());
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|req| req["method"] == "drawing.inspect"), "{seen:?}");
        assert!(!serde_json::to_string(&*seen).unwrap().contains(TOKEN), "the token crossed the wire: {seen:?}");
        drop(seen);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// While the launcher's switch doesn't let agents in and no window is published, calls work
    /// without a window, as plain `mcp` always did, held to no folders the command didn't give.
    #[test]
    fn live_without_the_switch_works_without_a_window() {
        let dir = temp("no-switch");
        let mut live = live(&dir, |_| false, None);
        assert_eq!(live.call("ping", json!({})), Ok(json!("pong")));
        assert!(!live.has_ui());
        assert_eq!(live.agent_folders().unwrap()["confined"], json!(false));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A connection file a crashed app left behind (nothing listens on its port) is not a window:
    /// the closed-app choice decides, and a headless session is held to the agent folders.
    #[test]
    fn live_with_the_app_closed_follows_the_closed_app_choice() {
        let dir = temp("closed");
        let gone = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = gone.local_addr().unwrap().port();
        drop(gone);
        publish(&dir, port, TOKEN);

        let err = live(&dir, |_| true, Some(WhenAppClosed::Error)).call("ping", json!({})).unwrap_err();
        assert!(err.contains("isn't running"), "{err}");

        let mut headless = live(&dir, |_| true, Some(WhenAppClosed::Headless));
        assert_eq!(headless.call("ping", json!({})), Ok(json!("pong")));
        let folders = headless.agent_folders().unwrap();
        assert_eq!(folders["confined"], json!(true));
        assert_eq!(folders["write_folder"], json!(dir.join("Agents").to_string_lossy()));
        let outside = dir.parent().unwrap().join("outside.png");
        let err = headless.call("ui.render", json!({"path": outside.to_string_lossy()})).unwrap_err();
        assert!(err.contains("outside the write root"), "a file outside the agent folder is refused: {err}");
        let inside = dir.join("Agents").join("plan.png");
        assert!(headless.call("ui.render", json!({"path": inside.to_string_lossy()})).is_ok(), "one inside it is written");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The command may give several roots of each kind. A session without a window is held to
    /// all of them: it opens from every read root and saves into every write root, and nowhere
    /// else; `agent_folders` names the first of each and lists them all.
    #[test]
    fn live_headless_session_is_held_to_every_root_the_command_gave() {
        let dir = temp("several-roots");
        let folder = |name: &str| {
            let path = dir.join(name);
            std::fs::create_dir_all(&path).unwrap();
            path
        };
        let (in1, in2, out1, out2, outside) = (folder("in1"), folder("in2"), folder("out1"), folder("out2"), folder("outside"));
        let path = |folder: &Path, name: &str| json!({"path": folder.join(name).to_string_lossy()});
        let mut cfg = LiveConfig::new(dir.clone());
        cfg.allowed = |_| false;
        cfg.default_folder = Some(dir.join("Agents"));
        cfg.read_roots = vec![in1.clone(), in2.clone()];
        cfg.write_roots = vec![out1.clone(), out2.clone()];
        let mut live = Live::new(cfg);

        // A picture written into each write root, and nowhere else.
        for out in [&out1, &out2] {
            let written = live.call("ui.render", path(out, "plan.png"));
            assert!(written.is_ok(), "{out:?} is a write root: {written:?}");
        }
        for refused in [&in2, &outside] {
            let err = live.call("ui.render", path(refused, "plan.png")).unwrap_err();
            assert!(err.contains("outside the write root"), "{refused:?}: {err}");
        }
        // The session's roots let it read from each read root and each write root, not from outside
        // (this build has no file formats to open a drawing with).
        let Some(Route::Headless(session)) = live.shared.current() else { panic!("a session without a window") };
        let roots = session.lock().unwrap().roots.clone().expect("held to roots");
        let reads = |folder: &Path| roots.check(folder.join("plan.dxf"), cadcraft_engine::file_access::Access::Read);
        for from in [&in1, &in2, &out1, &out2] {
            assert_eq!(reads(from), Ok(()), "{from:?}");
        }
        assert!(reads(&outside).is_err());

        let folders = live.agent_folders().unwrap();
        assert_eq!(folders["confined"], json!(true));
        let listed = |key: &str| folders[key].as_array().map_or(0, Vec::len);
        assert_eq!((listed("read_folders"), listed("write_folders")), (2, 2), "{folders}");
        assert_eq!(folders["write_folder"], json!(out1.to_string_lossy()), "the first is the one named");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The app's own write folder stands alone: the command's further write roots come only with
    /// the command's first one, never with a folder the lookup chose from the person's settings.
    #[test]
    fn further_write_roots_come_only_with_the_commands_first() {
        let dir = temp("own-folder");
        let (own, first, second) = (dir.join("own"), dir.join("first"), dir.join("second"));
        for folder in [&own, &first, &second] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let chosen = |write: &Path| {
            let mut folders = HeadlessFolders::default();
            folders.write = Some(write.to_path_buf());
            headless_session(&folders, Some(&first), std::slice::from_ref(&second), true).unwrap().roots.unwrap()
        };
        assert_eq!(chosen(&first).write_roots().len(), 2, "the command's first write root brings the second");
        assert_eq!(chosen(&own).write_roots().len(), 1, "another folder does not");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A program on the published port that doesn't hold the token gets nothing from the client:
    /// it can't prove itself, so no request is sent.
    #[test]
    fn a_window_without_the_token_is_refused() {
        let dir = temp("bad-token");
        let (port, seen) = agent_server(OTHER);
        publish(&dir, port, TOKEN);
        let err = live(&dir, |_| true, Some(WhenAppClosed::Error)).call("drawing.inspect", json!({})).unwrap_err();
        assert!(err.contains("did not prove"), "{err}");
        assert!(seen.lock().unwrap().iter().all(|req| req["method"] != "drawing.inspect"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
