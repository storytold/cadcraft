//! One CADCraft per Windows sign-in: a launch that only names files hands them to the CADCraft
//! that is already running, where they open as tabs, and exits.
//!
//! Outlook attachments, Explorer double-clicks and Open With all start `cadcraft.exe "<file>"`, so
//! without single instance, every file got its own process and window. The first CADCraft listens on a Unix
//! domain socket (Windows 10 1803 and later) in `%LOCALAPPDATA%\CADCraft`. The socket is named after the
//! Windows session (`instance-Console.sock`), so two sign-ins of the same user never open files in each
//! other's windows. The exchange is one line each way, a JSON request naming absolute paths and `ok`,
//! and the running app opens the paths exactly as File ▸ Open would. `--new-window` opens a window
//! of its own, and so does a launch with anything besides files (`--control`, `--sample`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(windows)]
use std::time::Duration;

/// Longest request read: one line of JSON, far longer than any real list of paths.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_REQUEST: u64 = 1 << 20;

/// How long either side waits for the other before giving up.
#[cfg(windows)]
const TIMEOUT: Duration = Duration::from_secs(5);

/// What this launch should do.
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Claim {
    /// The running CADCraft took the files: exit without a window.
    HandedOff,
    /// This is the first CADCraft: open a window and accept later launches' files.
    Primary(Server),
    /// Open a window of its own and accept nothing.
    Alone,
}

/// Files that later launches handed over, and how to wake the UI for them.
#[derive(Default)]
struct Inbox {
    paths: Vec<PathBuf>,
    wake: Option<Box<dyn Fn() + Send>>,
    /// No window will open delivered files any more ([`Server::close`]).
    closed: bool,
}

/// The first CADCraft's end of the socket. A background thread accepts launches until the
/// process exits; the UI picks their files up through [`Server::take_paths`].
#[derive(Clone)]
pub struct Server {
    inbox: Arc<Mutex<Inbox>>,
}

impl Server {
    #[cfg_attr(not(windows), allow(dead_code))]
    fn new() -> Self {
        Self { inbox: Arc::default() }
    }

    /// Queue files from another launch and wake the UI. `false`, queueing nothing, once the server
    /// is closed: that launch must then open its own window.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn deliver(&self, paths: Vec<String>) -> bool {
        let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
        if inbox.closed {
            return false;
        }
        inbox.paths.extend(paths.into_iter().map(PathBuf::from));
        if let Some(wake) = &inbox.wake {
            wake();
        }
        true
    }

    /// Stop taking files: the window failed for good and the process only waits on the error dialog
    /// (`start_failure`) before it exits. Later launches get no `ok`, so they open their own window.
    pub fn close(&self) {
        let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
        inbox.closed = true;
        if !inbox.paths.is_empty() {
            // No paths: the log is attached to bug reports.
            log::warn!("single instance: {} handed-over file(s) were never opened", inbox.paths.len());
        }
    }

    /// Register a callback to wake the UI when new files arrive.
    pub fn set_wake(&self, wake: impl Fn() + Send + 'static) {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner).wake = Some(Box::new(wake));
    }

    /// Take any queued paths delivered to this server.
    pub fn take_paths(&self) -> Vec<PathBuf> {
        std::mem::take(&mut self.inbox.lock().unwrap_or_else(PoisonError::into_inner).paths)
    }
}

/// The request a launch sends: `{"open":[…]}` and a newline.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn request(paths: &[String]) -> String {
    let mut line = serde_json::json!({ "open": paths }).to_string();
    line.push('\n');
    line
}

/// The paths a request names, or `None` when it isn't a request.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_request(line: &str) -> Option<Vec<String>> {
    let value: serde_json::Value = serde_json::from_str(line.trim_end()).ok()?;
    let open = value.get("open")?.as_array()?;
    let paths = open.iter().map(|p| p.as_str().filter(|s| !s.is_empty()).map(str::to_string)).collect::<Option<Vec<String>>>()?;
    (!paths.is_empty()).then_some(paths)
}

/// File arguments made absolute against this launch's working folder, as the request names them.
/// `None` when one isn't valid Unicode: JSON can't carry it unchanged, so that launch opens its
/// own window.
pub fn absolute(paths: &[PathBuf]) -> Option<Vec<String>> {
    paths.iter().map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()).into_os_string().into_string().ok()).collect()
}

/// Decide what this launch does. `files` are absolute ([`absolute`]); `may_hand_off` is false
/// when the launch asked for anything besides opening files, so it gets its own window.
/// `profile` is the Nightly profile root: its socket then lives in the profile, so a nightly launch
/// can never hand its files to a running stable CADCraft (and the reverse).
pub fn claim(files: &[String], may_hand_off: bool, profile: Option<&std::path::Path>) -> Claim {
    #[cfg(windows)]
    {
        match socket_path(profile) {
            Some(path) => claim_at(&path, files, may_hand_off),
            None => Claim::Alone,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (files, may_hand_off, profile);
        Claim::Alone
    }
}

/// The socket in `%LOCALAPPDATA%\CADCraft`, or `<profile>\single-instance` for a Nightly launch.
#[cfg(windows)]
fn socket_path(profile: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let name = socket_name(std::env::var("SESSIONNAME").ok().as_deref());
    if let Some(root) = profile {
        return Some(root.join("single-instance").join(name));
    }
    std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(|d| std::path::PathBuf::from(d).join("CADCraft").join(name))
}

/// The socket's file name for a Windows session (`SESSIONNAME`: `Console`, `RDP-Tcp#3`…): a 64-bit
/// FNV-1a hash of the whole name, so two sessions of one user practically never share a socket
/// (`RDP-Tcp#3` and `RDP-Tcp3` stay apart; a user has a handful of sessions, not billions), and the
/// name has a fixed, short length. A Windows socket path holds at most 107
/// bytes including `%LOCALAPPDATA%\CADCraft\`, so the name must not grow with the session's.
#[cfg_attr(not(windows), allow(dead_code))]
fn socket_name(session: Option<&str>) -> String {
    let hash = session.unwrap_or_default().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}.sock")
}

/// Held while a launch finds out whether it is the first, so launches that start together take turns.
#[cfg(windows)]
fn election(socket: &std::path::Path) -> Option<std::fs::File> {
    if let Some(dir) = socket.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(socket.with_extension("lock")).ok()?;
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                log::info!("single instance: no election lock ({e})");
                return None;
            }
        }
    }
}

/// [`claim`] with the socket at `path`.
#[cfg(windows)]
fn claim_at(path: &std::path::Path, files: &[String], may_hand_off: bool) -> Claim {
    use uds_windows::{UnixListener, UnixStream};
    let _election = election(path);
    for _ in 0..3 {
        match UnixStream::connect(path) {
            Ok(stream) => {
                if !may_hand_off {
                    return Claim::Alone;
                }
                return match hand_off(&stream, files) {
                    Ok(()) => Claim::HandedOff,
                    Err(e) => {
                        log::warn!("couldn't hand the files to the running CADCraft ({e}); opening a new window");
                        Claim::Alone
                    }
                };
            }
            // Only a refused or missing socket is stale: any other failure may come from a
            // listener that is alive, whose socket must not be taken over.
            Err(e) if !matches!(e.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound) => {
                log::warn!("single instance off: can't reach {} ({e})", path.display());
                return Claim::Alone;
            }
            Err(_) => match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                Err(e) => {
                    log::warn!("single instance off: can't clear {} ({e})", path.display());
                    return Claim::Alone;
                }
            },
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match UnixListener::bind(path) {
            Ok(listener) => return serve(listener),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => continue,
            Err(e) => {
                log::warn!("single instance off: can't listen at {} ({e})", path.display());
                return Claim::Alone;
            }
        }
    }
    Claim::Alone
}

/// Send `files` over `stream` and wait for the running app's `ok`.
#[cfg(windows)]
fn hand_off(stream: &uds_windows::UnixStream, files: &[String]) -> std::io::Result<()> {
    use std::io::{BufRead, Read, Write};
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut writer = stream;
    writer.write_all(request(files).as_bytes())?;
    let mut reply = String::new();
    std::io::BufReader::new(stream.take(16)).read_line(&mut reply)?;
    if reply == "ok\n" { Ok(()) } else { Err(std::io::Error::other("the running CADCraft didn't confirm")) }
}

/// Accept launches on a background thread for as long as the process runs.
#[cfg(windows)]
fn serve(listener: uds_windows::UnixListener) -> Claim {
    let server = Server::new();
    let inbox = Server { inbox: Arc::clone(&server.inbox) };
    let started = std::thread::Builder::new().name("single-instance".into()).spawn(move || {
        for stream in listener.incoming() {
            let result = stream.and_then(|s| receive(&s, &inbox));
            if let Err(e) = result {
                log::warn!("single instance: a launch's request failed ({e})");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
    match started {
        Ok(_) => Claim::Primary(server),
        Err(e) => {
            log::warn!("single instance off: no listener thread ({e})");
            Claim::Alone
        }
    }
}

/// Read one launch's request, queue its files and confirm.
#[cfg(windows)]
fn receive(stream: &uds_windows::UnixStream, server: &Server) -> std::io::Result<()> {
    use std::io::{BufRead, Read, Write};
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut line = String::new();
    std::io::BufReader::new(stream.take(MAX_REQUEST)).read_line(&mut line)?;
    if line.is_empty() {
        return Ok(());
    }
    let paths = parse_request(&line)
        .filter(|paths| paths.iter().all(|p| std::path::Path::new(p).is_absolute()))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "not an open request of absolute paths"))?;
    if !server.deliver(paths) {
        // Hang up without `ok`, so the launch opens its own window.
        return Ok(());
    }
    let mut writer = stream;
    writer.write_all(b"ok\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_names_its_paths_and_parses_back() {
        let paths = vec![r"C:\Plans\Ground floor.dwg".to_string(), "C:\\Plans\\Schnitt ä.dxf".to_string()];
        let line = request(&paths);
        assert!(line.ends_with('\n') && !line.trim_end().contains('\n'), "{line:?}");
        assert_eq!(parse_request(&line), Some(paths));
    }

    #[test]
    fn anything_else_is_not_a_request() {
        for line in ["", "ok\n", "{}", r#"{"open":[]}"#, r#"{"open":[""]}"#, r#"{"open":["a",1]}"#, r#"{"open":"a"}"#, "[\"a\"]"] {
            assert_eq!(parse_request(line), None, "{line:?}");
        }
    }

    #[test]
    fn the_socket_is_named_after_the_session() {
        let names = [None, Some(""), Some("Console"), Some("RDP-Tcp#3"), Some("RDP-Tcp3"), Some(r"..\x")];
        let sockets: Vec<String> = names.iter().map(|n| socket_name(*n)).collect();
        // No session name is the same as an empty one; every other name gets its own socket.
        assert_eq!(sockets[0], sockets[1]);
        let distinct: std::collections::HashSet<&String> = sockets[1..].iter().collect();
        assert_eq!(distinct.len(), names.len() - 1, "{sockets:?}");
        // Short, fixed and safe as a file name, whatever the session is called.
        let long = socket_name(Some(&"\u{10ffff}".repeat(32)));
        for s in sockets.iter().chain([&long]) {
            assert_eq!(s.len(), 21, "{s}");
            assert!(s.strip_suffix(".sock").is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit())), "{s}");
        }
        // Names that differ only past the 32nd character stay apart.
        let long = "S".repeat(40);
        assert_ne!(socket_name(Some(&long)), socket_name(Some(&long[..39])));
    }

    #[test]
    fn files_are_made_absolute() {
        let files = absolute(&[PathBuf::from("a.dwg")]).unwrap();
        assert_eq!(files.len(), 1);
        assert!(std::path::Path::new(&files[0]).is_absolute() && files[0].ends_with("a.dwg"), "{files:?}");
    }

    #[test]
    fn delivered_files_wait_for_the_ui_and_wake_it() {
        let server = Server::new();
        let woken = Arc::new(Mutex::new(0));
        let count = Arc::clone(&woken);
        server.set_wake(move || *count.lock().unwrap() += 1);
        server.deliver(vec!["a.dwg".into()]);
        server.deliver(vec!["b.dxf".into()]);
        assert_eq!(*woken.lock().unwrap(), 2);
        assert_eq!(server.take_paths(), [PathBuf::from("a.dwg"), PathBuf::from("b.dxf")]);
        assert!(server.take_paths().is_empty());
    }

    #[test]
    fn a_closed_server_refuses_files() {
        let server = Server::new();
        assert!(server.deliver(vec!["a.dwg".into()]));
        server.close();
        assert!(!server.deliver(vec!["b.dxf".into()]));
        assert_eq!(server.take_paths(), [PathBuf::from("a.dwg")]);
    }

    /// Removes a test's folder when the test ends, best effort: the listener thread keeps its socket
    /// open until the process exits.
    #[cfg(windows)]
    struct Cleanup(PathBuf);

    #[cfg(windows)]
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A fresh folder for one test, and its socket path. Both names stay short: a Windows socket path
    /// holds at most 107 bytes, and a long `%TEMP%` already uses most of them.
    #[cfg(windows)]
    fn socket_dir(test: &str) -> (Cleanup, PathBuf) {
        let dir = std::env::temp_dir().join(format!("cc-si-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.sock");
        (Cleanup(dir), path)
    }

    /// Whether a socket at `path` works here: it binds, a connection reaches it, and the file it
    /// leaves behind can be removed. It can't be bound when `%TEMP%` is too long, and in a process
    /// with a redirected `%LOCALAPPDATA%` it can bind there but not be reached or removed (Windows
    /// errors 10022 and 1920). The socket tests then skip instead of failing.
    #[cfg(windows)]
    fn sockets_work(path: &std::path::Path) -> bool {
        let reached = uds_windows::UnixListener::bind(path).and_then(|_listener| uds_windows::UnixStream::connect(path).map(drop));
        // The listener is closed by now, and its socket file stays behind.
        let removed = std::fs::remove_file(path);
        reached
            .and(removed)
            .map_err(|e| {
                // Straight to stderr: the test harness hides `eprintln!` from a test that passes.
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "skipping: no working AF_UNIX socket at {}: {e}", path.display());
            })
            .is_ok()
    }

    #[cfg(windows)]
    #[test]
    fn the_test_socket_path_stays_far_below_the_limit() {
        // Its own folder, with a name as long as the longest one used here: `socket_dir` empties the
        // folder, and the launches test may be using "together" at the same moment.
        let (_dir, path) = socket_dir("lengthck");
        let added = path.as_os_str().len() - std::env::temp_dir().as_os_str().len();
        assert!(added <= 40, "{added} bytes on top of %TEMP%");
    }

    /// The whole exchange over a real socket: a stale socket file is taken over, a later launch
    /// hands its files to that listener, one that asked for its own window gets it, and a request
    /// naming a relative path is refused.
    #[cfg(windows)]
    #[test]
    fn a_later_launch_hands_its_files_to_the_first() {
        let (dir, path) = socket_dir("handoff");
        if !sockets_work(&path) {
            return;
        }
        drop(uds_windows::UnixListener::bind(&path).unwrap());
        assert!(path.exists(), "the stale socket file stays behind");

        let Claim::Primary(server) = claim_at(&path, &[], false) else { panic!("the stale socket wasn't taken over") };
        let files = vec![dir.0.join("a.dwg").to_string_lossy().into_owned()];
        // The listener queues the files before it confirms, so they are there once this returns.
        assert!(matches!(claim_at(&path, &files, true), Claim::HandedOff));
        assert_eq!(server.take_paths(), [PathBuf::from(&files[0])]);
        assert!(matches!(claim_at(&path, &files, false), Claim::Alone));
        assert!(server.take_paths().is_empty());
        // Not confirmed, so that launch opens its own window and nothing is queued.
        assert!(matches!(claim_at(&path, &["a.dwg".to_string()], true), Claim::Alone));
        assert!(server.take_paths().is_empty());
        // The window failed and the error dialog is up: the launch isn't confirmed either.
        server.close();
        assert!(matches!(claim_at(&path, &files, true), Claim::Alone));
        assert!(server.take_paths().is_empty());
    }

    /// Launches that start together take turns: one opens the window, the others hand it their files.
    #[cfg(windows)]
    #[test]
    fn launches_at_once_open_one_window() {
        const LAUNCHES: usize = 6;
        let (dir, path) = socket_dir("together");
        if !sockets_work(&path) {
            return;
        }
        let start = Arc::new(std::sync::Barrier::new(LAUNCHES));
        let launches: Vec<_> = (0..LAUNCHES)
            .map(|i| {
                let (path, start) = (path.clone(), Arc::clone(&start));
                let file = dir.0.join(format!("{i}.dwg")).to_string_lossy().into_owned();
                std::thread::spawn(move || {
                    start.wait();
                    (file.clone(), claim_at(&path, &[file], true))
                })
            })
            .collect();
        let results: Vec<(String, Claim)> = launches.into_iter().map(|t| t.join().unwrap()).collect();
        let servers: Vec<&Server> = results.iter().filter_map(|(_, c)| if let Claim::Primary(s) = c { Some(s) } else { None }).collect();
        assert_eq!(servers.len(), 1, "one window");
        let mut handed: Vec<PathBuf> = results.iter().filter(|(_, c)| matches!(c, Claim::HandedOff)).map(|(f, _)| PathBuf::from(f)).collect();
        assert_eq!(handed.len(), LAUNCHES - 1, "the rest handed their files over");
        let mut received = servers[0].take_paths();
        handed.sort();
        received.sort();
        assert_eq!(received, handed);
    }

    /// A Nightly profile on Windows keeps its single-instance AF_UNIX socket under
    /// `<profile>\single-instance\*.sock`. Both a live socket (while a first Nightly copy is
    /// running and a second document launch prepares to hand off) and a leftover/stale socket
    /// (after the first copy exits, or from an earlier Nightly build) must pass profile
    /// validation, and the next launch must reclaim the stale socket and accept subsequent
    /// document handoffs.
    #[cfg(windows)]
    #[test]
    fn nightly_profile_allows_live_and_stale_single_instance_socket_for_handoff_and_reopen() {
        use std::ffi::OsString;

        use craft_nightly::{BuildFlavor, Profile, StartupOptions, launch_arguments, parse_startup, validate_and_prepare_root};

        let profile = std::env::temp_dir().join(format!("cc-ni-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&profile).unwrap();
        let _cleanup = Cleanup(profile.clone());

        // Without the environment fence: the shell running the tests may set `CADCRAFT_CONFIG_DIR`.
        let spec = craft_nightly::AppProfileSpec { forbidden_env_vars: &[], ..crate::profile_root::spec() };
        let prepare_profile = |doc: &str| {
            let argv = launch_arguments(&profile, &[OsString::from(doc)]);
            let launch = parse_startup(BuildFlavor::NightlyV1, &spec, argv, &StartupOptions::new()).unwrap();
            let Profile::NightlyV1(root) = launch.profile else {
                panic!("expected NightlyV1 profile");
            };
            validate_and_prepare_root(&root, &spec).unwrap();
            launch.passthrough_args
        };

        let sock_path = socket_path(Some(&profile)).unwrap();
        std::fs::create_dir_all(sock_path.parent().unwrap()).unwrap();
        if !sockets_work(&sock_path) {
            return;
        }

        // 1. Live socket in `<profile>\single-instance\*.sock`: second-document launch must not
        //    be refused by profile validation before handoff.
        let listener = uds_windows::UnixListener::bind(&sock_path).unwrap();
        assert_eq!(prepare_profile("second.dwg"), [OsString::from("second.dwg")]);

        // 2. First instance exits leaving a leftover/stale socket behind: reopening must pass
        //    profile validation and reclaim the socket as the new primary instance.
        drop(listener);
        assert!(sock_path.exists(), "stale socket remains after exit");
        assert_eq!(prepare_profile("reopen.dwg"), [OsString::from("reopen.dwg")]);
        let Claim::Primary(server) = claim(&[], false, Some(&profile)) else {
            panic!("failed to reclaim stale single-instance socket in nightly profile");
        };

        // 3. While the reclaimed primary instance is running (socket + election lock both live in
        //    `<profile>\single-instance`), launching a second document passes profile validation
        //    and hands off to the running instance.
        let second_doc = profile.join("second.dwg").to_string_lossy().into_owned();
        assert_eq!(prepare_profile(&second_doc), [OsString::from(&second_doc)]);
        assert!(matches!(claim(std::slice::from_ref(&second_doc), true, Some(&profile)), Claim::HandedOff));
        assert_eq!(server.take_paths(), [PathBuf::from(&second_doc)]);
    }
}
