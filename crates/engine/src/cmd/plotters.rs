//! Plotter configurations: PLOTTERMANAGER / -PLOTTERMANAGER, and the device and paper a page
//! setup or a plot uses.
//!
//! The built-in devices (`CADCraft PDF`, `CADCraft PNG`, `CADCraft SVG`) come first. They offer
//! the standard ISO and ANSI/ARCH paper sizes with 5 mm (ISO) or quarter-inch (inch sizes)
//! margins. User devices are `*.plotter.json` files ([`cadcraft_doc::PlotterConfig`],
//! `docs/plotters.md`) in a folder the host provides through [`set_plotter_store`]. Without
//! one, native builds use the `plotters` folder of the CADCraft settings directory and the web
//! keeps them for the session.

use std::sync::{Mutex, OnceLock};

use cadcraft_doc::{DevicePaper, Orientation, PageSetup, PlotOutput, PlotterConfig};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::{CommandSpec, Result, always, bad, has_doc, point_req, str_param};

use crate::{Accept, EngineError, Input, Interactive, Prompt, Session, Step};

/// Where plotter configuration files live. Names are file names ending in
/// [`cadcraft_doc::PLOTTER_FILE_EXT`]; the engine never passes paths.
#[derive(Clone, Copy)]
pub struct PlotterStore {
    /// File names in the folder.
    pub list: fn() -> std::result::Result<Vec<String>, String>,
    pub read: fn(&str) -> std::result::Result<String, String>,
    pub write: fn(&str, &str) -> std::result::Result<(), String>,
    pub delete: fn(&str) -> std::result::Result<(), String>,
}

static STORE: OnceLock<PlotterStore> = OnceLock::new();
static MEMORY: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Install the host's plotter folder (first call wins).
pub fn set_plotter_store(s: PlotterStore) {
    let _ = STORE.set(s);
}

impl PlotterStore {
    /// A folder kept in memory for the life of the process.
    pub fn memory() -> PlotterStore {
        fn lock() -> std::result::Result<std::sync::MutexGuard<'static, Vec<(String, String)>>, String> {
            MEMORY.lock().map_err(|_| "the plotter folder is unavailable".to_string())
        }
        PlotterStore {
            list: || Ok(lock()?.iter().map(|(n, _)| n.clone()).collect()),
            read: |n| lock()?.iter().find(|(f, _)| f == n).map(|(_, t)| t.clone()).ok_or_else(|| format!("{n}: no such file")),
            write: |n, t| {
                let mut m = lock()?;
                m.retain(|(f, _)| f != n);
                m.push((n.to_string(), t.to_string()));
                Ok(())
            },
            delete: |n| {
                let mut m = lock()?;
                let before = m.len();
                m.retain(|(f, _)| f != n);
                if m.len() == before { Err(format!("{n}: no such file")) } else { Ok(()) }
            },
        }
    }

    /// The `plotters` folder of the CADCraft settings directory ([`crate::settings_dir::current`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn settings_folder() -> PlotterStore {
        fn dir() -> std::result::Result<std::path::PathBuf, String> {
            crate::settings_dir::current()
                .map(|r| r.join("plotters"))
                .ok_or_else(|| "there is no settings folder for plotter configurations".to_string())
        }
        /// A plain file name of ours (no separators, no parent references).
        fn file(n: &str) -> std::result::Result<std::path::PathBuf, String> {
            let ok = n.ends_with(cadcraft_doc::PLOTTER_FILE_EXT) && !n.starts_with('.') && !n.contains(['/', '\\', ':']);
            if !ok {
                return Err(format!("`{n}` is not a plotter configuration file name"));
            }
            Ok(dir()?.join(n))
        }
        PlotterStore {
            list: || {
                let d = dir()?;
                crate::file_access::check_read(&d)?;
                let rd = match std::fs::read_dir(d) {
                    Ok(rd) => rd,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
                    Err(e) => return Err(e.to_string()),
                };
                Ok(rd
                    .filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .filter(|n| n.ends_with(cadcraft_doc::PLOTTER_FILE_EXT))
                    .take(MAX_DEVICES)
                    .collect())
            },
            read: |n| {
                let p = file(n)?;
                crate::file_access::check_read(&p)?;
                let len = std::fs::metadata(&p).map_err(|e| format!("{n}: {e}"))?.len();
                if len > cadcraft_doc::MAX_PLOTTER_FILE as u64 {
                    return Err(format!("{n}: the plotter configuration file is too large"));
                }
                std::fs::read_to_string(&p).map_err(|e| format!("{n}: {e}"))
            },
            write: |n, t| {
                let p = file(n)?;
                // Checked before the folder it lives in is created. The temporary file sits beside it.
                crate::file_access::check_write(&p)?;
                std::fs::create_dir_all(dir()?).map_err(|e| e.to_string())?;
                crate::atomic_write::write_atomic(&p, t.as_bytes()).map_err(|e| format!("{n}: {e}"))
            },
            delete: |n| {
                let p = file(n)?;
                crate::file_access::check_write(&p)?;
                std::fs::remove_file(p).map_err(|e| format!("{n}: {e}"))
            },
        }
    }
}

/// Where user devices are kept: the settings folder natively, memory on the web (or what a host or test installed).
fn store() -> PlotterStore {
    *STORE.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            PlotterStore::settings_folder()
        }
        #[cfg(target_arch = "wasm32")]
        {
            PlotterStore::memory()
        }
    })
}

/// A plot for a system printer: the PDF the PDF plotter wrote, and how to print it.
pub struct PrintJob<'a> {
    pub printer: &'a str,
    /// The paper's name as the printer's device lists it.
    pub paper: &'a str,
    pub paper_key: &'a str,
    /// Sheet dimensions used to render the PDF, in millimetres.
    pub size_mm: (f64, f64),
    pub copies: u32,
    pub title: &'a str,
    pub pdf: &'a [u8],
}

/// The host's printers: `list` gives them as devices (`system` set), `print` sends a job and
/// returns its id.
#[derive(Clone, Copy)]
pub struct SystemPrinters {
    pub list: fn() -> Vec<PlotterConfig>,
    pub print: fn(&PrintJob) -> std::result::Result<String, String>,
}

static PRINTERS: OnceLock<SystemPrinters> = OnceLock::new();

/// Install the host's printers (first call wins). Without them only files are plotted.
pub fn set_system_printers(p: SystemPrinters) {
    let _ = PRINTERS.set(p);
}

/// Most copies of one print job.
pub const MAX_COPIES: u64 = 999;

/// The system printers as last listed. Listing asks the system (CUPS can be slow, or hang), so
/// it runs on a background thread and this never waits for it: it returns the last list, and
/// starts listing again when there is none yet or it is a few seconds old. Until the first
/// listing finishes there are none; [`system_printers_pending`] says one is under way.
fn system_printers() -> Vec<PlotterConfig> {
    let Some(h) = PRINTERS.get() else { return Vec::new() };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut c = printer_cache();
        // A listing that hangs (a driver that never answers) is given up after PRINTERS_WAIT:
        // a new one may start, and nothing waits for the old one any more.
        if !c.listing_live() && c.workers < MAX_LISTING_WORKERS && c.at.is_none_or(|at| at.elapsed() >= PRINTERS_TTL) {
            let started = std::time::Instant::now();
            c.listing = Some(started);
            c.workers += 1;
            let list = h.list;
            let spawned = std::thread::Builder::new().name("system-printers".into()).spawn(move || {
                let _worker = ListingWorker { started };
                let found: Vec<PlotterConfig> = list().into_iter().filter(|p| p.system && !is_builtin(&p.name)).collect();
                printer_cache().complete(started, found);
            });
            if spawned.is_err() {
                c.listing = None;
                c.workers = c.workers.saturating_sub(1);
            }
        }
        c.list.clone()
    }
    #[cfg(target_arch = "wasm32")]
    {
        (h.list)().into_iter().filter(|p| p.system && !is_builtin(&p.name)).collect()
    }
}

/// How long a printer list is used before the system is asked again.
#[cfg(not(target_arch = "wasm32"))]
const PRINTERS_TTL: std::time::Duration = std::time::Duration::from_secs(5);

/// An expired driver call can remain blocked forever. Permit a replacement, but never let
/// repeated refreshes or TTL retries accumulate an unbounded number of blocked threads.
#[cfg(not(target_arch = "wasm32"))]
const MAX_LISTING_WORKERS: usize = 2;

/// Return the worker slot on completion, even if a host's listing hook panics: a listing that
/// ended without a list (the hook panicked) is no longer under way either, so nothing waits for
/// it and Refresh can start another.
#[cfg(not(target_arch = "wasm32"))]
struct ListingWorker {
    /// When the listing this worker runs started: its mark in [`PrinterCache::listing`].
    started: std::time::Instant,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for ListingWorker {
    fn drop(&mut self) {
        printer_cache().worker_ended(self.started);
    }
}

/// The last printer list, when it was made, and when a listing under way started.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct PrinterCache {
    list: Vec<PlotterConfig>,
    at: Option<std::time::Instant>,
    listing: Option<std::time::Instant>,
    published: Option<std::time::Instant>,
    /// Running calls, including expired listings whose driver has not returned yet.
    workers: usize,
    /// A wait for a listing ran out (a driver that never answers): commands stop waiting until a
    /// listing finishes again.
    hung: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl PrinterCache {
    fn complete(&mut self, started: std::time::Instant, found: Vec<PlotterConfig>) {
        if self.published.is_none_or(|published| started > published) {
            (self.list, self.at, self.hung, self.published) = (found, Some(std::time::Instant::now()), false, Some(started));
        }
        if self.listing == Some(started) {
            self.listing = None;
        }
    }

    /// A listing worker ended, with or without a list: its slot is free, and its listing (not a
    /// replacement started since) is no longer under way.
    fn worker_ended(&mut self, started: std::time::Instant) {
        self.workers = self.workers.saturating_sub(1);
        if self.listing == Some(started) {
            self.listing = None;
        }
    }

    /// A wait ran out: if the listing under way has itself run for [`PRINTERS_WAIT`], its driver
    /// doesn't answer and commands stop waiting for it. A listing started during the wait (after
    /// an older one expired) is younger and still gets its own wait.
    fn give_up(&mut self) {
        if self.listing.is_some_and(|t| t.elapsed() >= PRINTERS_WAIT) {
            self.hung = true;
        }
    }

    /// Whether a listing is under way and not yet given up (younger than [`PRINTERS_WAIT`]).
    fn listing_live(&self) -> bool {
        self.listing.is_some_and(|t| t.elapsed() < PRINTERS_WAIT)
    }
}

/// The process-wide printer cache; a panic while it was held doesn't keep the printers away.
#[cfg(not(target_arch = "wasm32"))]
fn printer_cache() -> std::sync::MutexGuard<'static, PrinterCache> {
    static CACHE: OnceLock<Mutex<PrinterCache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Ask the system for its printers again now (a printer was just installed or switched on):
/// the next device list starts a new listing instead of using one a few seconds old. A listing
/// under way is left to finish. Returns whether there are system printers in this build.
pub fn refresh_system_printers() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if PRINTERS.get().is_none() {
            return false;
        }
        {
            let mut c = printer_cache();
            (c.at, c.hung) = (None, false);
        }
        let _ = system_printers();
        true
    }
    #[cfg(target_arch = "wasm32")]
    PRINTERS.get().is_some()
}

/// Whether the system printers are being listed (a dialog showing devices redraws when it ends).
pub fn system_printers_pending() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        PRINTERS.get().is_some() && printer_cache().listing_live()
    }
    #[cfg(target_arch = "wasm32")]
    false
}

/// The system printer called `name`, for a command that is about to use it: from the last list,
/// else, while a listing is under way (the first one, or one started because the list is old),
/// waiting for it up to [`PRINTERS_WAIT`], so a printer named before the first listing ended is
/// still found. Only a command naming a device waits, never a dialog drawing its device list.
fn system_printer(name: &str) -> Option<PlotterConfig> {
    let find = |list: Vec<PlotterConfig>| list.into_iter().find(|p| p.name.eq_ignore_ascii_case(name.trim()));
    if let Some(p) = find(system_printers()) {
        return Some(p);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        wait_for_printers();
        find(printer_cache().list.clone())
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// Wait (up to [`PRINTERS_WAIT`]) for a system printer listing under way, starting one when the
/// list is old: for commands that report the devices, not for dialogs drawing them.
fn wait_for_printers() {
    let _ = system_printers();
    #[cfg(not(target_arch = "wasm32"))]
    {
        if printer_cache().hung {
            return;
        }
        let start = std::time::Instant::now();
        while system_printers_pending() && start.elapsed() < PRINTERS_WAIT {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // A listing still under way after the wait: given up only once it has run the full wait.
        printer_cache().give_up();
    }
}

/// [`devices`] for a command reporting them: the system printers listed first, if that is
/// under way.
fn listed_devices() -> Vec<PlotterConfig> {
    wait_for_printers();
    devices()
}

/// The device a command names (or a layout's page setup names, for a command about to plot):
/// a built-in device at once; otherwise, once a system printer listing under way has ended (up
/// to [`PRINTERS_WAIT`]), [`find_device`], so a printer is found and wins over a user device of
/// the same name even on the first plot after the app starts. Dialogs never wait.
fn named_device(name: &str) -> Option<PlotterConfig> {
    let n = name.trim();
    // No device ("" or "None", a page setup's usual one) needs no printer list.
    let none = n.is_empty() || n.eq_ignore_ascii_case("none");
    if !none && !BUILTIN.iter().any(|(b, _, _)| b.eq_ignore_ascii_case(n.strip_suffix(cadcraft_doc::PLOTTER_FILE_EXT).unwrap_or(n))) {
        wait_for_printers();
    }
    // One wait only: the printers as listed by now (a listing still under way after the wait
    // isn't waited for again here, nor by the unknown-device error).
    find_device(name)
}

/// Longest a plot waits for the system printers to be listed.
#[cfg(not(target_arch = "wasm32"))]
const PRINTERS_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Print `pdf` on the system printer `printer`; returns the job id.
pub(crate) fn print_pdf(cmd: &str, printer: &str, paper: &str, copies: u64, title: &str, pdf: &[u8], opts: &Value) -> Result<String> {
    let h = PRINTERS.get().ok_or_else(|| bad(cmd, "there are no system printers in this build"))?;
    let Some(dev) = system_printer(printer) else {
        return Err(bad(cmd, format!("unknown printer `{printer}`")));
    };
    let copies = copies.clamp(1, MAX_COPIES) as u32;
    (h.print)(&PrintJob {
        printer: &dev.name,
        paper,
        copies,
        title,
        pdf,
        paper_key: str_param(opts, "printerPaperKey").unwrap_or(paper),
        size_mm: (
            opts.get("printerSheetSize").and_then(|v| v.get(0)).and_then(Value::as_f64).unwrap_or(0.0),
            opts.get("printerSheetSize").and_then(|v| v.get(1)).and_then(Value::as_f64).unwrap_or(0.0),
        ),
    })
    .map_err(|e| bad(cmd, format!("{}: {e}", dev.name)))
}

/// Most user devices listed.
const MAX_DEVICES: usize = 1000;

/// The built-in devices: name, output, description.
const BUILTIN: [(&str, PlotOutput, &str); 3] = [
    ("CADCraft PDF", PlotOutput::Pdf, "Vector PDF"),
    ("CADCraft PNG", PlotOutput::Png, "Raster PNG image"),
    ("CADCraft SVG", PlotOutput::Svg, "Vector SVG image"),
];

/// A page setup's "no device" name.
const NO_DEVICE: &str = "None";

/// A built-in device writing `output` files on every standard paper, A4 by default.
fn builtin(name: &str, output: PlotOutput, description: &str) -> PlotterConfig {
    let papers = cadcraft_render::PAPER_SIZES
        .iter()
        .map(|p| DevicePaper { native_key: None, name: p.name.into(), width: p.width_mm, height: p.height_mm, margins: p.margins_mm() })
        .collect();
    let default_paper = cadcraft_render::paper_size("A4").map(|p| p.name.to_string()).unwrap_or_default();
    PlotterConfig {
        name: name.into(),
        description: description.into(),
        output,
        resolution: 300,
        orientation: Orientation::Landscape,
        default_paper,
        papers,
        system: false,
        system_default: false,
    }
}

fn builtins() -> Vec<PlotterConfig> {
    BUILTIN.iter().map(|(n, o, d)| builtin(n, *o, d)).collect()
}

fn is_builtin(name: &str) -> bool {
    BUILTIN.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(name.trim()))
}

/// The user's devices (unreadable files are skipped), sorted by name.
fn user_devices() -> Vec<PlotterConfig> {
    let st = store();
    let mut out: Vec<PlotterConfig> = (st.list)()
        .unwrap_or_default()
        .iter()
        .take(MAX_DEVICES)
        .filter_map(|f| PlotterConfig::from_file_text(&(st.read)(f).ok()?).ok())
        .filter(|c| !is_builtin(&c.name))
        .collect();
    out.sort_by_key(|c| c.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    out
}

/// Every device: the built-in ones first, then the system printers, then the user's.
pub fn devices() -> Vec<PlotterConfig> {
    let mut v = builtins();
    let printers = system_printers();
    v.extend(user_devices().into_iter().filter(|u| !printers.iter().any(|p| p.name.eq_ignore_ascii_case(&u.name))));
    let at = BUILTIN.len();
    v.splice(at..at, printers);
    v
}

/// Device names, built-in ones first, for a command reporting them (it waits for a system
/// printer listing under way).
pub fn device_names() -> Vec<String> {
    listed_devices().into_iter().map(|c| c.name).collect()
}

/// The device called `name` (any case; a `.plotter.json` suffix is ignored).
pub fn find_device(name: &str) -> Option<PlotterConfig> {
    let n = name.trim();
    let n = n.strip_suffix(cadcraft_doc::PLOTTER_FILE_EXT).unwrap_or(n);
    if n.is_empty() || n.eq_ignore_ascii_case(NO_DEVICE) {
        return None;
    }
    if let Some((b, o, d)) = BUILTIN.iter().find(|(b, _, _)| b.eq_ignore_ascii_case(n)) {
        return Some(builtin(b, *o, d));
    }
    if let Some(p) = system_printers().into_iter().find(|p| p.name.eq_ignore_ascii_case(n)) {
        return Some(p);
    }
    let st = store();
    let direct = cadcraft_doc::plotter_file_name(n).and_then(|f| PlotterConfig::from_file_text(&(st.read)(&f).ok()?).ok());
    direct.filter(|c| c.name.eq_ignore_ascii_case(n)).or_else(|| user_devices().into_iter().find(|c| c.name.eq_ignore_ascii_case(n)))
}

/// The paper of `dev` called `name`, also by a standard size's short name (`A3`, `Letter`…):
/// either way round, so a layout's `ISO A4 (210.00 x 297.00 MM)` finds a printer's `A4`.
pub(crate) fn device_paper<'a>(dev: &'a PlotterConfig, name: &str) -> Option<&'a DevicePaper> {
    dev.paper(name).or_else(|| {
        let standard = cadcraft_render::paper_size(name)?.name;
        dev.paper(standard).or_else(|| dev.papers.iter().find(|p| cadcraft_render::paper_size(&p.name).is_some_and(|s| s.name == standard)))
    })
}

/// A paper's stored portrait margins on the landscape sheet: the sheet's axes swap, so left and
/// right become bottom and top (#1266).
pub(crate) fn landscape_margins([l, b, r, t]: [f64; 4]) -> [f64; 4] {
    [t, l, b, r]
}

/// The inverse: a landscape page's margins on the stored portrait sheet, for a page that keeps
/// its paper when its orientation turns (#1266).
pub(crate) fn portrait_margins([l, b, r, t]: [f64; 4]) -> [f64; 4] {
    [b, r, t, l]
}

/// Put a device paper's name, size and printable area on a page setup.
fn set_paper(page: &mut PageSetup, p: &DevicePaper) {
    page.paper = p.name.clone();
    page.width_mm = p.width;
    page.height_mm = p.height;
    // The paper keeps its margins for its stored portrait sheet; the page measures them against
    // the sheet in the orientation it names, so they turn with it (#1266).
    page.margins_mm = if page.landscape { landscape_margins(p.margins) } else { p.margins };
}

/// The error for a device name not found, with the devices as listed now: it never waits for a
/// printer listing (the lookup that failed already did).
fn unknown_device(cmd: &str, name: &str) -> EngineError {
    let names: Vec<String> = devices().into_iter().map(|c| c.name).collect();
    bad(cmd, format!("unknown plotter `{name}` (devices: {})", names.join(", ")))
}

/// PAGESETUP's `device` and the device's papers. Sets `page.device` from `device` (`"None"`:
/// no device) and, from the page's device, the paper: `paper` when the device has it, else on a
/// device change the current paper if the device has it or the device's default paper, with the
/// paper's printable area. A device change also takes the device's default orientation unless
/// `landscape` is given. Returns whether the paper was set here (else `paper`, if any, is a
/// standard size for the caller to look up).
pub fn page_device(cmd: &str, p: &Value, page: &mut PageSetup) -> Result<bool> {
    page_device_with(cmd, p, page, named_device)
}

/// Apply a dialog's device change from the cached list without waiting for drivers.
pub fn page_device_now(cmd: &str, p: &Value, page: &mut PageSetup) -> Result<bool> {
    page_device_with(cmd, p, page, find_device)
}

fn page_device_with(cmd: &str, p: &Value, page: &mut PageSetup, lookup: fn(&str) -> Option<PlotterConfig>) -> Result<bool> {
    let given = match p.get("device") {
        Some(v) => Some(v.as_str().ok_or_else(|| bad(cmd, "`device` must be a plotter name"))?.trim()),
        None => None,
    };
    let dev = match given {
        Some(n) if n.is_empty() || n.eq_ignore_ascii_case(NO_DEVICE) => {
            page.device = NO_DEVICE.into();
            return Ok(false);
        }
        Some(n) => Some(lookup(n).ok_or_else(|| unknown_device(cmd, n))?),
        // A paper asked for on the page's own device: that device's papers, so a printer saved in
        // the page setup is waited for as one named would be (a command only; a dialog never waits).
        None if p.get("paper").is_some() => lookup(&page.device),
        None => find_device(&page.device),
    };
    let Some(dev) = dev else { return Ok(false) };
    let switched = !page.device.eq_ignore_ascii_case(&dev.name);
    page.device = dev.name.clone();
    if switched && p.get("landscape").is_none() {
        page.landscape = dev.orientation == Orientation::Landscape;
    }
    if let Some(name) = p.get("paper") {
        let name = name.as_str().ok_or_else(|| bad(cmd, "`paper` must be a paper name"))?;
        return match device_paper(&dev, name) {
            Some(pp) => {
                set_paper(page, pp);
                Ok(true)
            }
            None if given.is_some() => {
                let known: Vec<&str> = dev.papers.iter().map(|x| x.name.as_str()).take(50).collect();
                Err(bad(cmd, format!("plotter `{}` has no paper `{name}` (papers: {})", dev.name, known.join(", "))))
            }
            None => Ok(false),
        };
    }
    if given.is_some() {
        if let Some(pp) = device_paper(&dev, &page.paper).or_else(|| dev.default_paper()) {
            set_paper(page, pp);
        }
        return Ok(true);
    }
    Ok(false)
}

/// The output a path's extension (any case) asks for: png, svg or pdf; other extensions ask for none.
fn path_output(path: &str) -> Option<PlotOutput> {
    PlotOutput::parse(&std::path::Path::new(path).extension()?.to_string_lossy())
}

/// Why `dev` cannot write the file `path`: the path's extension asks for another format than the
/// device writes. `None` for a path the device can write (its own format, or an extension that
/// names none).
pub(crate) fn path_refusal(dev: &PlotterConfig, path: &str) -> Option<String> {
    let want = path_output(path)?;
    (dev.output != want).then(|| format!("plotter `{}` writes {}, but the path asks for {}", dev.name, dev.output.as_str(), want.as_str()))
}

/// The options PLOT / EXPORTPDF hand the plotter with `device` and the device's papers
/// resolved: `device` (else the layout's page setup device) picks the output (`output`: pdf,
/// png or svg; EXPORTPDF always writes PDF) and `resolution`; a paper of the device becomes
/// `width`/`height`/`margins` (mm) and, when not given, the device's orientation. Plots
/// without a device are unchanged.
pub(crate) fn plot_options(s: &Session, p: &Value, cmd: &str) -> Result<Value> {
    let given = str_param(p, "device").map(str::trim);
    // A single `layouts` entry is the sheet plotted, as `layout` names it: its page setup gives
    // the device and the paper. Several sheets plot each with its own page setup, into one PDF.
    let single = match p.get("layouts") {
        Some(Value::Array(a)) if a.len() == 1 => a.first().and_then(Value::as_str),
        _ => None,
    };
    let several = single.is_none() && p.get("layouts").is_some_and(|v| !v.is_null());
    let layout = match str_param(p, "layout").or(single) {
        Some(n) if n.eq_ignore_ascii_case("model") => None,
        Some(n) => s.doc()?.layout(n).map(|l| l.page.clone()),
        None => match s.space().layout() {
            Some(n) => s.doc()?.layout(n).map(|l| l.page.clone()),
            None => None,
        },
    };
    let dev = match given {
        Some(n) if n.is_empty() || n.eq_ignore_ascii_case(NO_DEVICE) => None,
        Some(n) => Some(named_device(n).ok_or_else(|| unknown_device(cmd, n))?),
        // The shown layout's device is not the sheets' device: it would send a set of sheets
        // meant for a PDF file to that layout's printer.
        None if several => None,
        None => layout.as_ref().and_then(|pg| named_device(&pg.device)),
    };
    let mut out = if p.is_object() { p.clone() } else { json!({}) };
    // Only a system printer chosen as the device prints (below): a `printer` passed with the
    // call is dropped, so EXPORTPDF always writes the PDF and PLOT without one writes its file.
    if let Some(o) = out.as_object_mut() {
        o.remove("printer");
        o.remove("printerPaper");
        o.remove("printerPaperKey");
    }
    // The plot stamp names the drawing and the device here; the plotter fills in each sheet's
    // layout, paper and scale.
    // Without a device, the built-in one for the format the path or `output` asks for.
    let by_path = if cmd == "exportpdf" { None } else { str_param(p, "path").and_then(path_output) };
    let no_device = if cmd == "exportpdf" {
        PlotOutput::Pdf
    } else {
        by_path.or_else(|| p.get("output").and_then(Value::as_str).and_then(PlotOutput::parse)).unwrap_or(PlotOutput::Pdf)
    };
    let builtin_name = BUILTIN.iter().find(|(_, o, _)| *o == no_device).map_or("CADCraft PDF", |(n, _, _)| *n);
    let device_name = dev.as_ref().map_or_else(|| builtin_name.to_string(), |d| d.name.clone());
    let text = stamp(s, p, cmd, &device_name)?;
    if let Some(o) = out.as_object_mut() {
        o.remove("stamp");
        if let Some(text) = text {
            o.insert("stamp".into(), json!(text));
        }
    }
    // The path's extension names the format, like EXPORT, unless a device is given; a given
    // device that writes another format is refused. EXPORTPDF always writes PDF.
    // A path whose extension names no format (or has none) would hold a PDF under that name:
    // refuse it, as EXPORT does, unless `output` or a device says what to write.
    if cmd == "plot"
        && by_path.is_none()
        && !p.get("output").and_then(Value::as_str).is_some_and(|o| PlotOutput::parse(o).is_some())
        && !(dev.is_some() && given.is_some_and(|n| !n.is_empty()))
        && let Some(path) = str_param(p, "path")
    {
        return Err(bad(
            cmd,
            format!("can't tell the format of `{path}`: give a path ending in .png, .svg or .pdf, or set `output` to png, svg or pdf"),
        ));
    }
    if let (Some(_), Some(dev), true) = (by_path, &dev, given.is_some_and(|n| !n.is_empty()))
        && let Some(why) = str_param(p, "path").and_then(|path| path_refusal(dev, path))
    {
        return Err(bad(cmd, why));
    }
    // An `output` that says another format than the path's extension is refused too, as a device
    // that does is: either way the file would not hold what its name says.
    if let (Some(want), Some(asked)) = (by_path, p.get("output").and_then(Value::as_str).and_then(PlotOutput::parse))
        && asked != want
    {
        return Err(bad(cmd, format!("`output` is {}, but the path asks for {}", asked.as_str(), want.as_str())));
    }
    let (Some(dev), Some(o)) = (dev, out.as_object_mut()) else {
        if let (Some(want), Some(o)) = (by_path, out.as_object_mut()) {
            o.insert("output".into(), json!(want.as_str()));
        }
        return Ok(out);
    };
    o.remove("device");
    let output = if cmd == "exportpdf" { PlotOutput::Pdf } else { by_path.unwrap_or(dev.output) };
    o.insert("output".into(), json!(output.as_str()));
    o.insert("resolution".into(), json!(dev.resolution));
    let paper = match str_param(p, "paper") {
        Some(name) => match device_paper(&dev, name) {
            Some(pp) => Some(pp),
            None => {
                let known: Vec<&str> = dev.papers.iter().map(|x| x.name.as_str()).take(50).collect();
                return Err(bad(cmd, format!("plotter `{}` has no paper `{name}` (papers: {})", dev.name, known.join(", "))));
            }
        },
        // A layout keeps its page setup's paper; model space takes the device's default.
        None if layout.is_none() => dev.default_paper(),
        None => None,
    };
    // A system printer gets the plotter's PDF, on the paper by its name on that printer
    // (EXPORTPDF still writes the PDF).
    if dev.system && cmd == "plot" && output == PlotOutput::Pdf {
        o.insert("printer".into(), json!(dev.name));
        let on = paper.map(|pp| pp.name.clone()).or_else(|| layout.as_ref().map(|pg| pg.paper.clone())).unwrap_or_default();
        if let Some(key) = paper.or_else(|| device_paper(&dev, &on)).and_then(|pp| pp.native_key.as_ref()) {
            o.insert("printerPaperKey".into(), json!(key));
        }
        o.insert("printerPaper".into(), json!(on));
    }
    // The stamp names the device's paper (the plotter only sees its size).
    if let (Some(pp), Some(Value::String(t))) = (paper, o.get_mut("stamp")) {
        *t = cadcraft_doc::fill_stamp(t, &[("paper", &pp.name)], false);
    }
    if let Some(pp) = paper {
        o.remove("paper");
        o.insert("width".into(), json!(pp.width));
        o.insert("height".into(), json!(pp.height));
        // The paper's margins belong to its stored portrait sheet; the plot draws on the sheet in
        // the orientation it names, so they turn to it (#1266).
        let landscape = p.get("landscape").and_then(Value::as_bool).unwrap_or_else(|| match &layout {
            Some(pg) => pg.landscape,
            None => dev.orientation == Orientation::Landscape,
        });
        let [l, b, r, t] = pp.margins;
        o.insert("margins".into(), json!(if landscape { [t, l, b, r] } else { [l, b, r, t] }));
        if p.get("landscape").is_none() && layout.is_none() {
            o.insert("landscape".into(), json!(landscape));
        }
    }
    Ok(out)
}

/// What PLOT's default plot stamp says: the drawing, the sheet, the device, the paper and the
/// scale.
pub const DEFAULT_STAMP: &str = "{drawing}, {layout}, {device}, {paper}, {scale}";

/// The plot stamp of a plot: `stamp: true` stamps [`DEFAULT_STAMP`], a text stamps that text
/// (with `{drawing}` and `{device}` filled in here, `{layout}`, `{paper}` and `{scale}` by the
/// plotter for each sheet), `false` or none doesn't stamp.
fn stamp(s: &Session, p: &Value, cmd: &str, device: &str) -> Result<Option<String>> {
    let template = match p.get("stamp") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => return Ok(None),
        Some(Value::Bool(true)) => DEFAULT_STAMP.to_string(),
        Some(Value::String(t)) => t.clone(),
        Some(_) => return Err(bad(cmd, "`stamp` must be true, false or the stamp's text")),
    };
    let drawing = s.state()?.title.clone();
    // One pass, and not the last: the plotter fills each sheet's fields, never these values.
    let template: String = template.chars().filter(|c| !c.is_control()).take(300).collect();
    let text = cadcraft_doc::fill_stamp(&template, &[("drawing", &drawing), ("device", device)], false);
    Ok((!text.trim().is_empty()).then_some(text))
}

/// Whether a plot draws transparency, as PLOTTRANSPARENCYOVERRIDE decides: 0 never, 2 always,
/// otherwise the plot's `plotTransparency` (`None` when it has none: the page setup decides).
pub(crate) fn plot_transparency(s: &Session, p: &Value) -> Option<bool> {
    match s.settings.plot_transparency_override {
        0 => Some(false),
        2 => Some(true),
        _ => p.get("plotTransparency").and_then(Value::as_bool),
    }
}

// ---------- PLOTWINDOW ----------

fn run_plotwindow(s: &mut Session, p: &Value) -> Result<Value> {
    let (a, b) = (point_req("plotwindow", p, "p1")?, point_req("plotwindow", p, "p2")?);
    set_plot_window(s, a, b)
}

fn set_plot_window(s: &mut Session, a: Vec2, b: Vec2) -> Result<Value> {
    let w = Bounds2::new(a, b);
    if !(w.width() > 0.0 && w.height() > 0.0) {
        return Err(bad("plotwindow", "the window needs a width and a height"));
    }
    s.plot_window = Some(w);
    Ok(json!({ "window": [[w.min.x, w.min.y], [w.max.x, w.max.y]] }))
}

/// PLOTWINDOW: two corners picked in the drawing, with the window's rectangle following the cursor.
#[derive(Default)]
struct PlotWindowM {
    first: Option<Vec2>,
}

impl Interactive for PlotWindowM {
    fn name(&self) -> &'static str {
        "PLOTWINDOW"
    }
    /// Ask for the first corner, then for the opposite one marked as a rectangle corner
    /// (`Prompt::corner`), so ORTHO does not bend the pick and the window keeps its area.
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.first {
            None => Prompt::new("Specify first corner", Accept::POINT),
            Some(a) => Prompt::new("Specify opposite corner", Accept::POINT).corner(a),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (i, self.first) {
            (Input::Point(p), None) => {
                self.first = Some(p);
                Ok(Step::Continue)
            }
            (Input::Point(p), Some(a)) => {
                set_plot_window(s, a, p)?;
                Ok(Step::Done)
            }
            (Input::Cancel, _) => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<cadcraft_doc::EntityKind> {
        let Some(a) = self.first else { return Vec::new() };
        let corners = [a, Vec2::new(c.x, a.y), c, Vec2::new(a.x, c.y), a];
        corners
            .windows(2)
            .filter_map(|w| match w {
                [p, q] => Some(super::helpers::line(*p, *q)),
                _ => None,
            })
            .collect()
    }
}

// ---------- PLOTTERMANAGER ----------

/// PLOTWINDOW and PLOTTERMANAGER.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("plotwindow", "Plot Window", run_plotwindow)
            .params("{p1: [x,y], p2: [x,y]} (typed: two corners): the window the Plot dialog's \"Window <\" plots, kept in the session")
            .enabled(has_doc)
            .noundo()
            .interactive(|_| Ok(Box::new(PlotWindowM::default()))),
        CommandSpec::new("plottermanager", "Plotter Manager...", run_plottermanager)
            .menu(&["File", "Plotter Manager..."])
            .params(
                "{action?: list (default)|get|new|set|delete|load|save|refresh (ask the system for its printers again), name?: device, from?: device to copy (new), output?: pdf|png|svg, description?, resolution?: dpi, orientation?: portrait|landscape, defaultPaper?, paper?: {name, width, height (mm), margins?: [l,b,r,t] mm} (set: add or replace), removePaper?: name (set), text? (load), path? (save: native only; without it returns `text`)} (typed: option prompts)",
            )
            .enabled(always)
            .noundo()
            .interactive(|_| Ok(Box::new(PlotterManagerM::default()))),
        CommandSpec::new("-plottermanager", "Plotter Manager", run_plottermanager)
            .params("as PLOTTERMANAGER (typed: option prompts)")
            .enabled(always)
            .noundo()
            .interactive(|_| Ok(Box::new(PlotterManagerM::default()))),
    ]
}

/// A system printer is the system's: PLOTTERMANAGER doesn't change or delete it (a user file
/// by its name would only be hidden behind it). A copy made with action `new` can be edited.
fn system_read_only(cmd: &str, name: &str) -> EngineError {
    bad(cmd, format!("`{name}` is a system printer: make a copy with action new, from `{name}`"))
}

/// A device as PLOTTERMANAGER reports it: name, description, output, whether it is built in, a
/// system printer or the default one, how many papers it has and its default paper.
fn summary(c: &PlotterConfig) -> Value {
    json!({
        "name": c.name,
        "description": c.description,
        "output": c.output.as_str(),
        "builtin": is_builtin(&c.name),
        "system": c.system,
        "default": c.system_default,
        "papers": c.papers.len(),
        "defaultPaper": c.default_paper,
    })
}

fn device_name(cmd: &str, p: &Value) -> Result<String> {
    let n = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`name` (a plotter name) is required"))?;
    // The whole name: a system printer's may be longer than a user device's, and a shortened
    // one could name another printer. `new` shortens the name it gives a user device.
    Ok(n.to_string())
}

/// Write a user device to the store.
fn save_device(cmd: &str, c: &PlotterConfig) -> Result<()> {
    let file = cadcraft_doc::plotter_file_name(&c.name).ok_or_else(|| bad(cmd, "the plotter has no name"))?;
    (store().write)(&file, &c.to_file_text()).map_err(|e| bad(cmd, e))
}

fn mm_param(cmd: &str, v: &Value, key: &str) -> Result<Option<f64>> {
    match v.get(key) {
        None => Ok(None),
        Some(x) => {
            let f = x.as_f64().filter(|f| f.is_finite() && *f > 0.0 && *f <= cadcraft_doc::MAX_PAPER_MM);
            f.map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a size in mm, up to {}", cadcraft_doc::MAX_PAPER_MM)))
        }
    }
}

/// Apply the editable fields of `p` to `c`.
fn edit_device(cmd: &str, c: &mut PlotterConfig, p: &Value) -> Result<()> {
    if let Some(d) = str_param(p, "description") {
        c.description = d.chars().take(1000).collect();
    }
    if let Some(o) = p.get("output") {
        c.output = o.as_str().and_then(PlotOutput::parse).ok_or_else(|| bad(cmd, "`output` must be pdf, png or svg"))?;
    }
    if let Some(r) = p.get("resolution") {
        let r = r.as_u64().filter(|r| (50..=2400).contains(r)).ok_or_else(|| bad(cmd, "`resolution` must be 50-2400 dpi"))?;
        c.resolution = u32::try_from(r).unwrap_or(300);
    }
    if let Some(o) = p.get("orientation") {
        c.orientation = match o.as_str().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("portrait") => Orientation::Portrait,
            Some("landscape") => Orientation::Landscape,
            _ => return Err(bad(cmd, "`orientation` must be portrait or landscape")),
        };
    }
    if let Some(rm) = str_param(p, "removePaper") {
        let before = c.papers.len();
        let target = c.paper(rm).map(|x| x.name.clone());
        c.papers.retain(|x| Some(&x.name) != target.as_ref());
        if c.papers.len() == before {
            return Err(bad(cmd, format!("`{}` has no paper `{rm}`", c.name)));
        }
    }
    if let Some(pv) = p.get("paper") {
        let name = pv.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
        let name = name.ok_or_else(|| bad(cmd, "`paper.name` is required"))?;
        let existing = c.paper(name).cloned();
        let (w, h) = match (mm_param(cmd, pv, "width")?, mm_param(cmd, pv, "height")?, &existing) {
            (Some(w), Some(h), _) => (w, h),
            (None, None, Some(e)) => (e.width, e.height),
            _ => return Err(bad(cmd, "`paper.width` and `paper.height` (mm) are both required")),
        };
        let margins = match pv.get("margins") {
            None => match existing.as_ref() {
                // Stored margins belong to the stored portrait sheet; naming the same sheet
                // landscape turns them back, so re-saving a paper does not refuse its own
                // margins.
                // Naming the sheet landscape turns the stored portrait margins to it, whatever
                // its new sides: sanitization turns them back for the stored (portrait) sheet.
                Some(e) if w > h => {
                    let [l, b, r, t] = e.margins;
                    [t, l, b, r]
                }
                _ => existing.as_ref().map(|e| e.margins).unwrap_or([0.0; 4]),
            },
            Some(m) => {
                let a: Vec<f64> = m.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
                match a[..] {
                    [l, b, r, t] if a.iter().all(|v| v.is_finite() && (0.0..=1000.0).contains(v)) && l + r < w && b + t < h => [l, b, r, t],
                    _ => return Err(bad(cmd, "`paper.margins` must be [left, bottom, right, top] in mm, leaving a printable area")),
                }
            }
        };
        let new = DevicePaper { native_key: None, name: name.into(), width: w, height: h, margins };
        match existing.and_then(|e| c.papers.iter().position(|x| x.name == e.name)) {
            Some(i) => {
                if let Some(slot) = c.papers.get_mut(i) {
                    *slot = new;
                }
            }
            None if c.papers.len() >= cadcraft_doc::MAX_DEVICE_PAPERS => return Err(bad(cmd, "the plotter has too many papers")),
            None => c.papers.push(new),
        }
    }
    if let Some(d) = str_param(p, "defaultPaper") {
        let n = c.paper(d).map(|x| x.name.clone()).ok_or_else(|| bad(cmd, format!("`{}` has no paper `{d}`", c.name)))?;
        c.default_paper = n;
    }
    Ok(())
}

/// PLOTTERMANAGER: list, refresh, read, change, load, export and delete plotter configurations
/// (user devices only; system printers are listed, not edited); any file is held to the automation roots.
fn run_plottermanager(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plottermanager";
    let action = str_param(p, "action").unwrap_or("list").trim().to_ascii_lowercase();
    match action.as_str() {
        "list" => {
            // Under the roots a refused settings folder is an error, not a short list.
            if crate::file_access::current().is_some() {
                (store().list)().map_err(|e| bad(cmd, e))?;
            }
            Ok(json!({ "devices": listed_devices().iter().map(summary).collect::<Vec<_>>() }))
        }
        // The system's printers asked for again; `list` (or the Plot dialog) shows them once
        // that listing ends.
        "refresh" => Ok(json!({ "printers": refresh_system_printers(), "pending": system_printers_pending() })),
        "get" => {
            let n = device_name(cmd, p)?;
            // A printer named before the first listing ended is waited for, as PLOT does.
            let c = named_device(&n).ok_or_else(|| unknown_device(cmd, &n))?;
            let mut v = serde_json::to_value(&c).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                o.insert("builtin".into(), json!(is_builtin(&c.name)));
                o.insert("system".into(), json!(c.system));
                o.insert("default".into(), json!(c.system_default));
            }
            Ok(v)
        }
        "new" => {
            let name: String = device_name(cmd, p)?.chars().take(cadcraft_doc::MAX_PLOTTER_NAME).collect();
            if find_device(&name).is_some() {
                return Err(bad(cmd, format!("plotter `{name}` already exists")));
            }
            let file = cadcraft_doc::plotter_file_name(&name).ok_or_else(|| bad(cmd, "`name` is empty"))?;
            if (store().list)().unwrap_or_default().iter().any(|f| f.eq_ignore_ascii_case(&file)) {
                return Err(bad(cmd, format!("a plotter file `{file}` already exists")));
            }
            let mut c = match str_param(p, "from") {
                // A system printer named before the first listing ended is waited for, as `get`
                // does: it wins over a user device of the same name whenever the copy is made.
                Some(f) => named_device(f).ok_or_else(|| unknown_device(cmd, f))?,
                None => {
                    // A copy of the built-in device for the output: the standard papers.
                    let output = match p.get("output") {
                        Some(o) => o.as_str().and_then(PlotOutput::parse).ok_or_else(|| bad(cmd, "`output` must be pdf, png or svg"))?,
                        None => PlotOutput::Pdf,
                    };
                    let (b, o, _) = BUILTIN.iter().find(|(_, o, _)| *o == output).copied().unwrap_or(("CADCraft PDF", PlotOutput::Pdf, ""));
                    builtin(b, o, "")
                }
            };
            c.name = name;
            c.description = String::new();
            // A copy of a system printer is a user device: it is neither the spooler's nor its default.
            (c.system, c.system_default) = (false, false);
            edit_device(cmd, &mut c, p)?;
            let c = c.sanitized();
            save_device(cmd, &c)?;
            Ok(summary(&c))
        }
        "set" => {
            let name = device_name(cmd, p)?;
            if is_builtin(&name) {
                return Err(bad(cmd, format!("`{name}` is built in: make a copy with action new, from `{name}`")));
            }
            // Waits for a listing under way, as get does: a system printer of that name wins over
            // a user device file and is refused, whenever the call comes.
            let mut c = named_device(&name).ok_or_else(|| unknown_device(cmd, &name))?;
            if c.system {
                return Err(system_read_only(cmd, &c.name));
            }
            edit_device(cmd, &mut c, p)?;
            if c.papers.is_empty() {
                return Err(bad(cmd, "a plotter needs at least one paper"));
            }
            let c = c.sanitized();
            save_device(cmd, &c)?;
            Ok(serde_json::to_value(&c).unwrap_or(Value::Null))
        }
        "delete" => {
            let name = device_name(cmd, p)?;
            if is_builtin(&name) {
                return Err(bad(cmd, format!("`{name}` is built in and can't be deleted")));
            }
            let c = named_device(&name).ok_or_else(|| unknown_device(cmd, &name))?;
            if c.system {
                return Err(system_read_only(cmd, &c.name));
            }
            let file = cadcraft_doc::plotter_file_name(&c.name).ok_or_else(|| bad(cmd, "the plotter has no name"))?;
            (store().delete)(&file).map_err(|e| bad(cmd, e))?;
            Ok(json!({ "deleted": c.name }))
        }
        "load" => {
            let text = str_param(p, "text").ok_or_else(|| bad(cmd, "`text` (the file's contents) is required"))?;
            let mut c = PlotterConfig::from_file_text(text).map_err(|e| bad(cmd, e))?;
            if let Some(n) = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
                c.name = n.chars().take(cadcraft_doc::MAX_PLOTTER_NAME).collect();
            }
            if is_builtin(&c.name) {
                return Err(bad(cmd, format!("`{}` is a built-in plotter's name: pass another `name`", c.name)));
            }
            if c.papers.is_empty() {
                return Err(bad(cmd, "the plotter configuration has no papers"));
            }
            save_device(cmd, &c)?;
            Ok(summary(&c))
        }
        "save" => {
            let name = device_name(cmd, p)?;
            let text = named_device(&name).ok_or_else(|| unknown_device(cmd, &name))?.to_file_text();
            match str_param(p, "path") {
                None => Ok(json!({ "name": name, "text": text })),
                Some(_path) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        crate::file_access::check_write(_path).map_err(|e| bad(cmd, e))?;
                        std::fs::write(_path, &text).map_err(|e| bad(cmd, format!("{_path}: {e}")))?;
                        Ok(json!({ "name": name, "path": _path }))
                    }
                    #[cfg(target_arch = "wasm32")]
                    Err(bad(cmd, "paths are not available on the web; omit `path` to get the file as `text`"))
                }
            }
        }
        other => Err(bad(cmd, format!("unknown action `{other}` (list, get, new, set, delete, load, save, refresh)"))),
    }
}

// ---------- -PLOTTERMANAGER prompts ----------

const OPTIONS: &[&str] = &["?", "New", "Delete", "Paper"];
const KW: Accept = Accept { point: false, number: false, text: false, select: false, enter: true };

#[derive(Clone, Debug, Default)]
enum Stage {
    #[default]
    Option,
    NewName,
    NewOutput(String),
    Delete,
    PaperDevice,
    PaperName(String),
    PaperSize(String, String),
}

/// PLOTTERMANAGER typed: list the devices (`?`), create one (`New`: name, output), delete one
/// or add a paper size to one (`Paper`: device, paper name, `width,height` in mm).
#[derive(Default)]
pub struct PlotterManagerM {
    stage: Stage,
}

fn typed(i: &Input) -> Option<String> {
    match i {
        Input::Text(t) | Input::Keyword(t) => Some(t.trim().to_string()).filter(|t| !t.is_empty()),
        _ => None,
    }
}

/// A command refusal as a re-prompt message.
fn retry(e: EngineError) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => EngineError::Other(msg),
        other => other,
    }
}

impl Interactive for PlotterManagerM {
    fn name(&self) -> &'static str {
        "PLOTTERMANAGER"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.stage {
            Stage::Option => Prompt::new("Enter a plotter option", KW).kw(OPTIONS).default("?"),
            Stage::NewName => Prompt::new("Enter a name for the new plotter", Accept::TEXT),
            Stage::NewOutput(_) => Prompt::new("Enter the output", KW).kw(&["Pdf", "PNg", "Svg"]).default("Pdf"),
            Stage::Delete => Prompt::new("Enter the plotter to delete", Accept::TEXT),
            Stage::PaperDevice => Prompt::new("Enter the plotter to add a paper size to", Accept::TEXT),
            Stage::PaperName(_) => Prompt::new("Enter the paper name", Accept::TEXT),
            Stage::PaperSize(..) => Prompt::new("Enter the paper width,height in mm", Accept::TEXT),
        }
    }
    /// The next answer at the PLOTTERMANAGER prompts: an option, then the names and sizes it asks for.
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        let t = typed(&i);
        let need = |t: Option<String>| t.ok_or_else(|| EngineError::Other("Requires a name.".into()));
        match self.stage.clone() {
            Stage::Option => {
                let k = match i {
                    Input::Enter => "?".to_string(),
                    Input::Keyword(k) => k,
                    _ => return Err(EngineError::Other("Invalid option keyword.".into())),
                };
                self.stage = match k.as_str() {
                    "New" => Stage::NewName,
                    "Delete" => Stage::Delete,
                    "Paper" => Stage::PaperDevice,
                    _ => {
                        for c in listed_devices() {
                            let kind = if is_builtin(&c.name) {
                                "built-in"
                            } else if c.system {
                                "system printer"
                            } else {
                                "user"
                            };
                            // The system's default printer says so, as in the dialogs' device lists.
                            let default = if c.system_default { " (default)" } else { "" };
                            s.echo(format!("{}{default} ({}, {kind}, {} paper sizes)", c.name, c.output.as_str().to_uppercase(), c.papers.len()));
                        }
                        return Ok(Step::Done);
                    }
                };
                Ok(Step::Continue)
            }
            Stage::NewName => {
                let n = need(t)?;
                if find_device(&n).is_some() {
                    return Err(EngineError::Other(format!("Plotter \"{n}\" already exists.")));
                }
                self.stage = Stage::NewOutput(n);
                Ok(Step::Continue)
            }
            Stage::NewOutput(name) => {
                let output = t.unwrap_or_else(|| "pdf".into());
                run_plottermanager(s, &json!({ "action": "new", "name": name, "output": output })).map_err(retry)?;
                s.echo(format!("Plotter \"{name}\" created."));
                Ok(Step::Done)
            }
            Stage::Delete => {
                let n = need(t)?;
                let r = run_plottermanager(s, &json!({ "action": "delete", "name": n })).map_err(retry)?;
                s.echo(format!("Plotter \"{}\" deleted.", r.get("deleted").and_then(Value::as_str).unwrap_or_default()));
                Ok(Step::Done)
            }
            Stage::PaperDevice => {
                let n = need(t)?;
                let c = find_device(&n).ok_or_else(|| EngineError::Other(format!("Plotter \"{n}\" not found.")))?;
                if is_builtin(&c.name) {
                    return Err(EngineError::Other(format!("\"{}\" is built in; create a new plotter first.", c.name)));
                }
                if c.system {
                    return Err(system_read_only("plottermanager", &c.name));
                }
                self.stage = Stage::PaperName(c.name);
                Ok(Step::Continue)
            }
            Stage::PaperName(dev) => {
                self.stage = Stage::PaperSize(dev, need(t)?);
                Ok(Step::Continue)
            }
            Stage::PaperSize(dev, paper) => {
                let text = need(t)?;
                let nums: Vec<f64> = text.split(',').map(|x| crate::units::parse_distance(x.trim())).collect::<Option<Vec<_>>>().unwrap_or_default();
                let [w, h] = nums[..] else {
                    return Err(EngineError::Other("Enter width,height in mm.".into()));
                };
                let p = json!({ "action": "set", "name": dev, "paper": { "name": paper, "width": w, "height": h } });
                run_plottermanager(s, &p).map_err(retry)?;
                s.echo(format!("Paper \"{paper}\" added to \"{dev}\"."));
                Ok(Step::Done)
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod cache_regressions {
    use super::*;

    #[test]
    fn replacement_listings_do_not_starve_completed_results_or_overwrite_newer_lists() {
        let older = std::time::Instant::now();
        let newer = older + std::time::Duration::from_secs(1);
        let mut cache = PrinterCache { listing: Some(newer), ..Default::default() };
        let device = |name: &str| PlotterConfig { name: name.into(), ..Default::default() };
        cache.complete(older, vec![device("older")]);
        assert_eq!(cache.list[0].name, "older");
        assert_eq!(cache.listing, Some(newer), "the replacement is still pending");
        cache.complete(newer, vec![device("newer")]);
        cache.complete(older, vec![device("stale")]);
        assert_eq!(cache.list[0].name, "newer");
        assert!(cache.listing.is_none());
    }

    /// A wait that runs out gives up only on a listing that has run the full wait itself, not on
    /// one that started during the wait (#2171 review).
    #[test]
    fn only_a_listing_that_ran_the_full_wait_is_given_up() {
        let now = std::time::Instant::now();
        let mut fresh = PrinterCache { listing: Some(now), ..PrinterCache::default() };
        fresh.give_up();
        assert!(!fresh.hung, "a listing that just started is not hung");
        let Some(old) = now.checked_sub(PRINTERS_WAIT + std::time::Duration::from_millis(50)) else { return };
        let mut stuck = PrinterCache { listing: Some(old), ..PrinterCache::default() };
        stuck.give_up();
        assert!(stuck.hung, "a listing past the wait is given up");
        let mut idle = PrinterCache::default();
        idle.give_up();
        assert!(!idle.hung, "no listing, nothing to give up");
    }
}

#[cfg(test)]
mod paper_regressions {
    use super::*;

    /// A layout's paper by its standard full name finds the printer's paper listed by the short
    /// name (`A4`), so the job carries the printer's own key (#2171 review).
    #[test]
    fn a_standard_full_name_finds_a_printers_short_name() {
        let a4 = DevicePaper { native_key: Some("A4".into()), name: "A4".into(), width: 210.0, height: 297.0, margins: [5.0; 4] };
        let dev = PlotterConfig { name: "Office".into(), papers: vec![a4], system: true, ..PlotterConfig::default() };
        let full = cadcraft_render::paper_size("A4").map(|p| p.name).unwrap_or_default();
        assert_ne!(full, "A4", "the standard size has a longer name");
        assert_eq!(device_paper(&dev, full).and_then(|p| p.native_key.as_deref()), Some("A4"));
        assert!(device_paper(&dev, "A3").is_none(), "another size is not found");
    }
}
