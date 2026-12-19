//! Plain `cadcraft-cli mcp`: tools go to the open CADCraft window while the person lets agents use
//! it, found through the connection file the app publishes in its settings folder, and otherwise to
//! a session without a window, as `mcp` always did (`--headless` forces that). With the suite's
//! `AI-MCP` flag the ArtCraft Launcher's switch lets agents in; without it Options › AI Agents › Let
//! AI agents use this window ([`agent_settings::consent`]). The file is read again on every tool call, so
//! the app may start, quit or move to another port while the MCP client stays connected; the
//! client's configuration holds no port and no token. The CLI starts plain `mcp` only with both
//! automation roots (AGENTS.md rule 18), and the window is used only while the agent folders it
//! holds requests to lie inside them ([`window_held`], [`window_inside`]), asked before every call;
//! otherwise the session works without a window inside the roots.
//! `mcp --connect PORT` takes no roots: it works in the window that takes agents on PORT, inside
//! the agent folders the window keeps it to ([`connect_window`]).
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
use cadcraft_engine::file_access::{Access, AutomationRoots};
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

/// The folders the open window holds agent requests to, as it enforces them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldFolders {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
}

/// The `agent_folders` tool's answer for the window that holds agents to `held`: the first folder
/// of each kind.
fn held_reply(held: Option<&HeldFolders>) -> Value {
    let mut shown = AgentFolders::default();
    shown.read = held.and_then(|h| h.read.first().cloned());
    shown.write = held.and_then(|h| h.write.first().cloned());
    folders_reply(&shown, held.is_some())
}

/// The folders `window` holds agent requests to, as it reports them (`agents.folders`): what it
/// enforces, not what the settings file says, which can differ (another window with the same
/// settings folder saved other folders, or the window's own save failed). `None` when it holds
/// them to no folders; `Err` when it can't be asked or doesn't say.
pub fn window_held(window: &mut Remote) -> Result<Option<HeldFolders>, String> {
    let answer = window.call("agents.folders", json!({}))?;
    if answer["confined"] != json!(true) {
        return Ok(None);
    }
    let list = |key: &str| {
        answer[key]
            .as_array()
            .ok_or_else(|| format!("the {APP_NAME} window didn't name its agent folders"))?
            .iter()
            .map(|p| p.as_str().map(PathBuf::from).ok_or_else(|| format!("the {APP_NAME} window named an agent folder that isn't text")))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(Some(HeldFolders { read: list("read")?, write: list("write")? }))
}

/// `None` when the folders the window holds agents to (`held`, [`window_held`]) lie inside
/// `roots`: the window reads from its read folders and reads and writes in its write folders, so
/// the roots must allow the same. Otherwise why not.
pub fn window_inside(roots: &AutomationRoots, held: &HeldFolders) -> Option<String> {
    // A file in the write folder: the folder itself is never written.
    let write = held.write.iter().flat_map(|f| [(f.clone(), f.clone(), Access::Read), (f.clone(), f.join("drawing.dwg"), Access::Write)]);
    let checks = held.read.iter().map(|f| (f.clone(), f.clone(), Access::Read)).chain(write);
    for (folder, path, access) in checks {
        if let Err(e) = roots.check(&path, access) {
            return Some(format!("the {APP_NAME} window's agent folder {} isn't inside the automation roots ({e})", folder.display()));
        }
    }
    None
}

/// `cadcraft-cli mcp --connect PORT`: the open window that takes agents on `port`, with its
/// settings in `dir`, signed in with its token. The window holds every call to its agent folders,
/// as it holds plain `mcp`'s. `Err` says why not when no window takes agents on `port`: an app
/// started with `cadcraft --control PORT` publishes no agent connection, since it keeps agents
/// inside no folders, so it is never one.
pub fn connect_window(dir: &Path, port: u16) -> Result<Remote, String> {
    let no_folders = format!(
        "an app started with `{APP_EXE} --control {port}` keeps agents inside no folders, so --connect takes only the port the {APP_NAME} window serves agents on while agents may use it (Options › AI Agents)"
    );
    let window = match agents::find_window(dir, APP_NAME)? {
        Some(w) if w.port == port => w,
        Some(w) => return Err(format!("the {APP_NAME} window takes agents on port {}, not {port}; {no_folders}", w.port)),
        None => return Err(format!("no {APP_NAME} window takes agents now; {no_folders}")),
    };
    Remote::signed_in(&window.addr(), window.token).map_err(|e| e.to_string())
}

/// `mcp --connect PORT --lazy` (or `--launch`): [`connect_window`] at the first call instead of at
/// startup, opening the app first with `launch` when no window takes agents on the port yet.
pub struct WindowOnPort {
    dir: PathBuf,
    port: u16,
    launch: Option<LaunchFn>,
    launch_timeout: Duration,
    remote: Option<Remote>,
}

impl WindowOnPort {
    /// The window with its settings in `dir` that takes agents on `port`, reached at the first call.
    pub fn new(dir: PathBuf, port: u16, launch: Option<LaunchFn>) -> Self {
        WindowOnPort { dir, port, launch, launch_timeout: LAUNCH_TIMEOUT, remote: None }
    }

    /// The window, reached (and opened, with `launch`) now if it wasn't yet.
    fn reach(&mut self) -> Result<&mut Remote, String> {
        let remote = match self.remote.take() {
            Some(remote) => remote,
            None => match (connect_window(&self.dir, self.port), &self.launch) {
                (Ok(remote), _) => remote,
                (Err(_), Some(launch)) => {
                    launch().map_err(|e| format!("couldn't start {APP_NAME}: {e}"))?;
                    let started = std::time::Instant::now();
                    let deadline = started.checked_add(self.launch_timeout).unwrap_or(started);
                    loop {
                        std::thread::sleep(agents::LAUNCH_POLL);
                        match connect_window(&self.dir, self.port) {
                            Ok(remote) => break remote,
                            Err(e) if std::time::Instant::now() >= deadline => {
                                return Err(format!("{APP_NAME} was started but didn't take agents on port {} in time: {e}", self.port));
                            }
                            Err(_) => {}
                        }
                    }
                }
                (Err(e), None) => return Err(e),
            },
        };
        Ok(self.remote.insert(remote))
    }
}

impl Backend for WindowOnPort {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.reach()?.call(method, params)
    }
    fn has_ui(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        match &self.remote {
            Some(remote) => remote.describe(),
            None => format!("the {APP_NAME} window that takes agents on port {}, reached at the first call", self.port),
        }
    }
    fn agent_folders(&mut self) -> Result<Value, String> {
        Ok(held_reply(window_held(self.reach()?)?.as_ref()))
    }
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
    allowed: fn(&Path) -> bool,
    /// The command's roots, which the window's agent folders must lie inside ([`window_inside`]).
    roots: Result<Option<Arc<AutomationRoots>>, String>,
    /// The session inside the command's roots, made when the window's folders weren't: it stays,
    /// so the drawing doesn't move under the agent.
    kept: Mutex<Option<Arc<Mutex<HeadlessSession>>>>,
}

/// Where one call goes: the window, or a session without one.
enum Target {
    Window(Arc<Mutex<Remote>>),
    Headless(Arc<Mutex<HeadlessSession>>),
}

impl Live {
    /// The lookup with `cfg`; nothing is looked up until the first call.
    pub fn new(cfg: LiveConfig) -> Self {
        let LiveConfig { config_dir, when_closed, read_roots, write_roots, launch, launch_timeout, allowed, default_folder } = cfg;
        let roots = AutomationRoots::with_roots(&read_roots, &write_roots);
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
        shared.default_folder = default_folder;
        Live { shared: agents::Live::new(shared), config_dir, allowed, roots, kept: Mutex::new(None) }
    }

    /// Where this call goes: where the lookup says, except a window that holds agents to folders
    /// outside the command's roots (asked each time, [`window_held`]), for which the session works
    /// without a window inside the roots from then on. A window that can't be asked fails this call.
    fn route(&self) -> Result<Target, String> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = kept.as_ref() {
            return Ok(Target::Headless(Arc::clone(session)));
        }
        match self.shared.resolve()? {
            Route::Window(window) => {
                let roots = self.roots.clone()?;
                let Some(command_roots) = roots.as_deref() else { return Ok(Target::Window(window)) };
                let held = window_held(&mut window.lock().unwrap_or_else(PoisonError::into_inner))
                    .map_err(|e| format!("couldn't ask the {APP_NAME} window which folders it holds agents to: {e} (a {APP_NAME} older than this command can't answer: restart it)"))?;
                if held.is_some_and(|held| window_inside(command_roots, &held).is_none()) {
                    return Ok(Target::Window(window));
                }
                let session = Arc::new(Mutex::new(roots_session(roots)));
                *kept = Some(Arc::clone(&session));
                Ok(Target::Headless(session))
            }
            Route::Headless(session) => Ok(Target::Headless(session)),
        }
    }
}

/// A session without a window held to the command's `roots`.
fn roots_session(roots: Option<Arc<AutomationRoots>>) -> HeadlessSession {
    let mut shown = AgentFolders::default();
    shown.read = roots.as_ref().and_then(|r| r.read_roots().first().cloned());
    shown.write = roots.as_ref().and_then(|r| r.write_roots().first().cloned());
    HeadlessSession { confined: roots.is_some(), backend: Headless::default().with_automation_roots(roots.clone()), folders: shown, roots }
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
        match self.route()? {
            Target::Window(window) => window.lock().unwrap_or_else(PoisonError::into_inner).call(method, params),
            Target::Headless(session) => session.lock().unwrap_or_else(PoisonError::into_inner).backend.call(method, params),
        }
    }
    /// A window may answer while agents are allowed and the session hasn't gone headless.
    fn has_ui(&self) -> bool {
        if self.kept.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            return false;
        }
        match self.shared.current() {
            Some(Route::Window(_)) => true,
            Some(Route::Headless(_)) => false,
            None => (self.allowed)(&self.config_dir),
        }
    }
    fn describe(&self) -> String {
        if let Some(session) = self.kept.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            return session.lock().unwrap_or_else(PoisonError::into_inner).backend.describe();
        }
        match self.shared.current() {
            Some(Route::Window(window)) => window.lock().unwrap_or_else(PoisonError::into_inner).describe(),
            Some(Route::Headless(session)) => session.lock().unwrap_or_else(PoisonError::into_inner).backend.describe(),
            None => "the open CADCraft window while agents may use it, otherwise a headless session".into(),
        }
    }
    fn agent_folders(&mut self) -> Result<Value, String> {
        match self.route()? {
            Target::Window(window) => Ok(held_reply(window_held(&mut window.lock().unwrap_or_else(PoisonError::into_inner))?.as_ref())),
            Target::Headless(session) => {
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
    /// handshake with `token`, then `agents.folders` answered `held` and every other request
    /// `{"window": true}`. Returns the port and every line it read.
    fn agent_server(token: &'static str, held: Value) -> (u16, Arc<Mutex<Vec<Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { continue };
                let log = Arc::clone(&log);
                let held = held.clone();
                std::thread::spawn(move || {
                    let mut out = conn.try_clone().unwrap();
                    let mut handshake = ServerHandshake::new();
                    let mut signed_in = false;
                    for line in BufReader::new(conn).lines() {
                        let Ok(line) = line else { return };
                        let req: Value = serde_json::from_str(&line).unwrap();
                        log.lock().unwrap().push(req.clone());
                        let reply = if signed_in {
                            let result = if req["method"] == "agents.folders" { held.clone() } else { json!({"window": true}) };
                            json!({"id": req["id"], "ok": true, "result": result})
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

    /// The window's answer to `agents.folders` for a window that holds agents to `write` (and to no
    /// read folder).
    fn holding(write: &Path) -> Value {
        json!({"confined": true, "read": [], "write": [write.to_string_lossy()]})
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
        let (port, seen) = agent_server(TOKEN, holding(&dir.join("Agents")));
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

    /// `--connect PORT` works in the window that takes agents on that port, which holds the calls
    /// to its agent folders. Another port, or an app that publishes no agent connection (one
    /// started with `--control`, which keeps agents inside no folders), is refused.
    #[test]
    fn connect_works_only_in_the_window_that_takes_agents_on_the_port() {
        let dir = temp("connect");
        let err = connect_window(&dir, 1).err().unwrap();
        assert!(err.contains("no CADCraft window takes agents") && err.contains("--control 1"), "{err}");

        let (port, seen) = agent_server(TOKEN, holding(&dir.join("Agents")));
        publish(&dir, port, TOKEN);
        let mut window = connect_window(&dir, port).unwrap();
        assert_eq!(window.call("drawing.inspect", json!({})), Ok(json!({"window": true})));
        assert!(seen.lock().unwrap().iter().any(|req| req["method"] == "drawing.inspect"));

        let other = port.wrapping_add(1).max(1);
        let err = connect_window(&dir, other).err().unwrap();
        assert!(err.contains(&format!("takes agents on port {port}, not {other}")), "{err}");

        // At the first call, the same window; its folders are the agent folders.
        let mut lazy = WindowOnPort::new(dir.clone(), port, None);
        assert_eq!(lazy.call("ping", json!({})), Ok(json!({"window": true})));
        let folders = lazy.agent_folders().unwrap();
        assert_eq!((folders["confined"].clone(), folders["write_folder"].clone()), (json!(true), json!(dir.join("Agents").to_string_lossy())));
        let err = WindowOnPort::new(dir.clone(), other, None).call("ping", json!({})).unwrap_err();
        assert!(err.contains("not"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Plain `mcp` works in the window only while its agent folders lie inside the command's
    /// roots; otherwise it works without a window inside the roots, and stays there.
    #[test]
    fn the_window_is_used_only_inside_the_commands_roots() {
        let with_roots = |dir: &Path, root: &Path| {
            let mut cfg = LiveConfig::new(dir.to_path_buf());
            cfg.allowed = |_| true;
            cfg.default_folder = Some(dir.join("Agents"));
            cfg.read_roots = vec![root.to_path_buf()];
            cfg.write_roots = vec![root.to_path_buf()];
            Live::new(cfg)
        };
        let dir = temp("roots-window");
        let (port, _) = agent_server(TOKEN, holding(&dir.join("Agents")));
        publish(&dir, port, TOKEN);
        let mut inside = with_roots(&dir, &dir);
        assert_eq!(inside.call("ping", json!({})), Ok(json!({"window": true})), "the agent folder lies inside the roots");
        assert!(inside.has_ui());

        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let mut outside = with_roots(&dir, &elsewhere);
        assert_eq!(outside.call("ping", json!({})), Ok(json!("pong")), "the agent folder lies outside them");
        assert!(!outside.has_ui());
        let folders = outside.agent_folders().unwrap();
        assert_eq!(folders["write_folder"], json!(std::fs::canonicalize(&elsewhere).unwrap().to_string_lossy()));
        let err = outside.call("ui.render", json!({"path": dir.join("Agents").join("plan.png").to_string_lossy()})).unwrap_err();
        assert!(err.contains("outside the write root"), "the window's folder is refused: {err}");
        assert_eq!(outside.call("ping", json!({})), Ok(json!("pong")), "and the session stays without the window");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The roots are checked against the folders the window holds agents to, not the settings
    /// file: another window with the same settings folder may have saved folders inside the roots
    /// while this one still holds agents to one outside them, or its own save failed.
    #[test]
    fn the_window_is_asked_which_folders_it_holds_agents_to() {
        let dir = temp("roots-held");
        let (inside, outside) = (dir.join("inside"), dir.join("outside"));
        for folder in [&inside, &outside] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let mut saved = agent_settings::AgentSettings::default();
        saved.write_root = inside.to_string_lossy().into_owned();
        agent_settings::save(&dir, &saved).unwrap();
        let (port, seen) = agent_server(TOKEN, holding(&outside));
        publish(&dir, port, TOKEN);
        let mut cfg = LiveConfig::new(dir.clone());
        cfg.allowed = |_| true;
        cfg.read_roots = vec![inside.clone()];
        cfg.write_roots = vec![inside.clone()];
        let mut live = Live::new(cfg);
        assert_eq!(live.call("ping", json!({})), Ok(json!("pong")), "the window holds agents outside the roots, whatever the file says");
        assert!(!live.has_ui());
        assert!(seen.lock().unwrap().iter().all(|req| req["method"] != "ping"), "nothing but the question went to the window");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A program on the published port that doesn't hold the token gets nothing from the client:
    /// it can't prove itself, so no request is sent.
    #[test]
    fn a_window_without_the_token_is_refused() {
        let dir = temp("bad-token");
        let (port, seen) = agent_server(OTHER, holding(&dir.join("Agents")));
        publish(&dir, port, TOKEN);
        let err = live(&dir, |_| true, Some(WhenAppClosed::Error)).call("drawing.inspect", json!({})).unwrap_err();
        assert!(err.contains("did not prove"), "{err}");
        assert!(seen.lock().unwrap().iter().all(|req| req["method"] != "drawing.inspect"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
