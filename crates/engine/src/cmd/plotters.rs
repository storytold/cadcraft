//! Plotter configurations: PLOTTERMANAGER / -PLOTTERMANAGER, and the device and paper a page
//! setup or a plot uses.
//!
//! The built-in devices (`CADCraft PDF`, `CADCraft PNG`, `CADCraft JPEG`, `CADCraft SVG`) come first. They offer
//! the standard ISO and ANSI/ARCH paper sizes with 5 mm (ISO) or quarter-inch (inch sizes)
//! margins. User devices are `*.plotter.json` files ([`cadcraft_doc::PlotterConfig`],
//! `docs/plotters.md`) in a folder the host provides through [`set_plotter_store`]. Without
//! one, native builds use the `plotters` folder of the CADCraft settings directory and the web
//! keeps them for the session.

use std::sync::{Mutex, OnceLock};

use cadcraft_doc::{DevicePaper, Drawing, Orientation, PageSetup, PlotOutput, PlotterConfig};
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
        // One listing at a time: one that never ends (a spooler that never answers) is no longer
        // waited for after PRINTERS_STUCK, but no other starts beside it, so a hung spooler
        // holds one thread, not one more each time. The last list stays in use meanwhile.
        if c.listing.is_none() && c.at.is_none_or(|at| at.elapsed() >= PRINTERS_TTL) {
            c.listing = Some(std::time::Instant::now());
            let list = h.list;
            let spawned = std::thread::Builder::new().name("system-printers".into()).spawn(move || {
                let found: Vec<PlotterConfig> = list().into_iter().filter(|p| p.system && !is_builtin(&p.name)).collect();
                let mut c = printer_cache();
                (c.list, c.at, c.listing) = (found, Some(std::time::Instant::now()), None);
            });
            if spawned.is_err() {
                c.listing = None;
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

/// How long a listing may run before it is no longer waited for (see [`system_printers`]).
#[cfg(not(target_arch = "wasm32"))]
const PRINTERS_STUCK: std::time::Duration = std::time::Duration::from_secs(60);

/// The last printer list, when it was made, and when a listing under way started.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct PrinterCache {
    list: Vec<PlotterConfig>,
    at: Option<std::time::Instant>,
    listing: Option<std::time::Instant>,
}

#[cfg(not(target_arch = "wasm32"))]
fn printer_cache() -> std::sync::MutexGuard<'static, PrinterCache> {
    static CACHE: OnceLock<Mutex<PrinterCache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether the system printers are being listed (a dialog showing devices redraws when it ends).
pub fn system_printers_pending() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        PRINTERS.get().is_some() && printer_cache().listing.is_some_and(|at| at.elapsed() < PRINTERS_STUCK)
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
        let start = std::time::Instant::now();
        while system_printers_pending() && start.elapsed() < PRINTERS_WAIT {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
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
pub(crate) fn named_device(name: &str) -> Option<PlotterConfig> {
    let n = name.trim();
    let n = n.strip_suffix(cadcraft_doc::PLOTTER_FILE_EXT).unwrap_or(n);
    // No device, a built-in one, or printers listed once already (a later listing only refreshes
    // them): nothing to wait for.
    let listed = || {
        #[cfg(not(target_arch = "wasm32"))]
        {
            printer_cache().at.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        true
    };
    if !(n.is_empty() || n.eq_ignore_ascii_case(NO_DEVICE) || BUILTIN.iter().any(|(b, _, _)| b.eq_ignore_ascii_case(n)) || listed()) {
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
pub(crate) fn print_pdf(cmd: &str, printer: &str, paper: &str, copies: u64, title: &str, pdf: &[u8]) -> Result<String> {
    let h = PRINTERS.get().ok_or_else(|| bad(cmd, "there are no system printers in this build"))?;
    let Some(dev) = system_printer(printer) else {
        return Err(bad(cmd, format!("unknown printer `{printer}`")));
    };
    let copies = copies.clamp(1, MAX_COPIES) as u32;
    (h.print)(&PrintJob { printer: &dev.name, paper, copies, title, pdf }).map_err(|e| bad(cmd, format!("{}: {e}", dev.name)))
}

/// Most user devices listed.
const MAX_DEVICES: usize = 1000;

/// The built-in devices: name, output, description.
const BUILTIN: [(&str, PlotOutput, &str); 4] = [
    ("CADCraft PDF", PlotOutput::Pdf, "Vector PDF"),
    ("CADCraft PNG", PlotOutput::Png, "Raster PNG image"),
    ("CADCraft JPEG", PlotOutput::Jpg, "Raster JPEG image"),
    ("CADCraft SVG", PlotOutput::Svg, "Vector SVG image"),
];

/// A page setup's "no device" name.
const NO_DEVICE: &str = "None";

fn builtin(name: &str, output: PlotOutput, description: &str) -> PlotterConfig {
    let papers = cadcraft_render::PAPER_SIZES
        .iter()
        .map(|p| DevicePaper { name: p.name.into(), width: p.width_mm, height: p.height_mm, margins: p.margins_mm() })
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
    }
}

fn builtins() -> Vec<PlotterConfig> {
    BUILTIN.iter().map(|(n, o, d)| builtin(n, *o, d)).collect()
}

/// Whether `name` is one of the built-in devices (any case).
pub fn is_builtin(name: &str) -> bool {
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

/// The paper of `dev` called `name`, also by a standard size's short name (`A3`, `Letter`…).
pub(crate) fn device_paper<'a>(dev: &'a PlotterConfig, name: &str) -> Option<&'a DevicePaper> {
    dev.paper(name).or_else(|| dev.paper(cadcraft_render::paper_size(name)?.name))
}

/// Whether `page`'s sheet is one of the user's own size (#4080): its name names no paper of `dev`
/// (without a device, no standard size) of the same size.
pub fn custom_paper(dev: Option<&PlotterConfig>, page: &PageSetup) -> bool {
    const SAME_MM: f64 = 0.5;
    let (w, h) = (page.width_mm.min(page.height_mm), page.width_mm.max(page.height_mm));
    let same = |a: f64, b: f64| (a.min(b) - w).abs() <= SAME_MM && (a.max(b) - h).abs() <= SAME_MM;
    match dev {
        Some(d) => !device_paper(d, &page.paper).is_some_and(|pp| same(pp.width, pp.height)),
        None => !cadcraft_render::paper_size(&page.paper).is_some_and(|ps| same(ps.width_mm, ps.height_mm)),
    }
}

/// Give `page` a sheet of the user's own size, `w` × `h` mm (named in that order, stored portrait),
/// as PAGESETUP's `width` and `height` do; the orientation and margins stay as they are.
pub fn set_custom_size(page: &mut PageSetup, w: f64, h: f64) {
    page.paper = format!("User ({w:.2} x {h:.2} MM)");
    page.width_mm = w.min(h);
    page.height_mm = w.max(h);
}

/// The printer paper a sheet called `name`, `width_mm` × `height_mm`, is printed on: the paper of
/// that name and size, else (a sheet named as another device or a standard size names it, "ISO
/// A4 (210.00 x 297.00 MM)" for the printer's "A4") the printer's paper of the same size, a
/// bordered one before a borderless one. `None` when the printer has no such sheet.
fn printer_paper<'a>(dev: &'a PlotterConfig, name: &str, width_mm: f64, height_mm: f64) -> Option<&'a DevicePaper> {
    const SAME_MM: f64 = 0.5;
    let near = |a: f64, b: f64| (a - b).abs() <= SAME_MM;
    let (w, h) = (width_mm.min(height_mm), width_mm.max(height_mm));
    let same = |pp: &&DevicePaper| near(pp.width.min(pp.height), w) && near(pp.width.max(pp.height), h);
    let bordered = |pp: &&DevicePaper| pp.margins.iter().any(|m| *m > 0.0);
    device_paper(dev, name).filter(same).or_else(|| dev.papers.iter().filter(same).find(bordered)).or_else(|| dev.papers.iter().find(same))
}

/// A paper's stored portrait margins on the landscape sheet: the sheet's axes swap, so left and
/// right become bottom and top (#1266).
pub fn landscape_margins([l, b, r, t]: [f64; 4]) -> [f64; 4] {
    [t, l, b, r]
}

/// The inverse: a landscape page's margins on the stored portrait sheet, for a page that keeps
/// its paper when its orientation turns (#1266).
pub fn portrait_margins([l, b, r, t]: [f64; 4]) -> [f64; 4] {
    [b, r, t, l]
}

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
/// A device named here that is a system printer not listed yet is waited for (see
/// [`named_device`]); dialogs use [`page_device_listed`], which never waits.
pub fn page_device(cmd: &str, p: &Value, page: &mut PageSetup) -> Result<bool> {
    page_device_by(cmd, p, page, named_device)
}

/// [`page_device`] for a dialog: devices as listed now (the dialog offers only those), without
/// waiting for the system printers.
pub fn page_device_listed(cmd: &str, p: &Value, page: &mut PageSetup) -> Result<bool> {
    page_device_by(cmd, p, page, find_device)
}

fn page_device_by(cmd: &str, p: &Value, page: &mut PageSetup, lookup: fn(&str) -> Option<PlotterConfig>) -> Result<bool> {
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
        None => find_device(&page.device),
    };
    let Some(dev) = dev else { return Ok(false) };
    let switched = !page.device.eq_ignore_ascii_case(&dev.name);
    // A sheet of the user's own size stays as it is on a device that writes a file: size,
    // orientation and margins; a printer prints only its own papers.
    let keep = given.is_some() && p.get("paper").is_none() && !dev.system && custom_paper(find_device(&page.device).as_ref(), page);
    page.device = dev.name.clone();
    if keep {
        return Ok(false);
    }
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

/// The output a path's extension (any case) asks for: png, jpg, svg or pdf; other extensions ask for none.
fn path_output(path: &str) -> Option<PlotOutput> {
    PlotOutput::parse(&std::path::Path::new(path).extension()?.to_string_lossy())
}

/// A plot must not replace a drawing, even when the device or command fixes the format.
/// A name with no extension is still allowed when the format is known.
pub(crate) fn path_refusal(dev: Option<&PlotterConfig>, path: &str) -> Option<String> {
    let file = std::path::Path::new(path.trim_end_matches([' ', '.']));
    if file.extension().is_some() && cadcraft_doc::Format::from_path(file).is_some_and(cadcraft_doc::Format::is_drawing) {
        return Some(format!("cannot plot to the drawing file `{path}`"));
    }
    let dev = dev?;
    let want = path_output(path)?;
    (dev.output != want).then(|| format!("plotter `{}` writes {}, but the path asks for {}", dev.name, dev.output.as_str(), want.as_str()))
}

/// The options PLOT / EXPORTPDF hand the plotter with `device` and the device's papers
/// resolved: `device` (else the sheet's saved page setup device: the layout's, or Model's) picks
/// the output (`output`: pdf, png, jpg or svg; EXPORTPDF always writes PDF) and `resolution`; a
/// paper of the device becomes `width`/`height`/`margins` (mm) and, when not given, the device's
/// orientation. Without a device the call's options pass through, except `output`: PLOT's path
/// extension names it, and EXPORTPDF's is always pdf.
pub(crate) fn plot_options(s: &Session, p: &Value, cmd: &str) -> Result<Value> {
    let given = str_param(p, "device").map(str::trim);
    // The sheet plotted: `layout`, else the one sheet `layouts` names, else the current tab
    // (only when no sheet selection was supplied: a multi-sheet `layouts` request must not
    // inherit the active Model tab's saved device).
    let only = p.get("layouts").and_then(Value::as_array).filter(|a| a.len() == 1).and_then(|a| a.first()?.as_str());
    let layouts_given = p.get("layouts").is_some_and(|v| !v.is_null());
    let target = str_param(p, "layout").or(only);
    let current = !layouts_given && target.is_none();
    let is_model = match target {
        Some(n) => n.eq_ignore_ascii_case("model"),
        None => current && s.space().layout().is_none(),
    };
    let layout = match target {
        Some(n) if n.eq_ignore_ascii_case("model") => None,
        Some(n) => s.doc()?.layout(n).map(|l| l.page.clone()),
        None if current => match s.space().layout() {
            Some(n) => s.doc()?.layout(n).map(|l| l.page.clone()),
            None => None,
        },
        None => None,
    };
    // A saved Model page setup (Apply to Model, or a file's Model layout) names the device and
    // sheet a Model plot uses when the plot doesn't, as a layout's page setup does for a layout.
    // The default page CADCraft writes for Model when no setup was saved (and a Model page that
    // only remembers a plot style table) is not one: it must not override a device's default paper.
    let model_page = if is_model {
        s.doc().ok().and_then(|d| {
            let page = d.model_page.clone()?;
            cadcraft_render::paper::model_page_saved(d, &page).then_some(page)
        })
    } else {
        None
    };
    let dev = match given {
        Some(n) if n.is_empty() || n.eq_ignore_ascii_case(NO_DEVICE) => None,
        Some(n) => Some(named_device(n).ok_or_else(|| unknown_device(cmd, n))?),
        None => {
            layout.as_ref().map(|pg| pg.device.clone()).or_else(|| model_page.as_ref().map(|pg| pg.device.clone())).and_then(|n| named_device(&n))
        }
    };
    let mut out = if p.is_object() { p.clone() } else { json!({}) };
    // Only a system printer chosen as the device prints (below): a `printer` passed with the
    // call is dropped, so EXPORTPDF always writes the PDF and PLOT without one writes its file.
    if let Some(o) = out.as_object_mut() {
        o.remove("printer");
        o.remove("printerPaper");
    }
    // The path's extension names the format, like EXPORT, unless a device is given; a given
    // device that writes another format is refused. EXPORTPDF always writes PDF.
    let by_path = if cmd == "exportpdf" { None } else { str_param(p, "path").and_then(path_output) };
    let chosen = dev.as_ref().filter(|_| cmd == "plot" && given.is_some_and(|n| !n.is_empty()));
    if let Some(why) = str_param(p, "path").and_then(|path| path_refusal(chosen, path)) {
        return Err(bad(cmd, why));
    }
    // A path whose extension names no format (or has none) would hold a PDF under that name:
    // refuse it, as EXPORT does, unless `output` or a device says what to write.
    if cmd == "plot"
        && by_path.is_none()
        && p.get("output").and_then(Value::as_str).is_none_or(|o| PlotOutput::parse(o).is_none())
        && !(dev.is_some() && given.is_some_and(|n| !n.is_empty()))
        && let Some(path) = str_param(p, "path")
    {
        return Err(bad(
            cmd,
            format!("can't tell the format of `{path}`: give a path ending in .png, .jpg, .svg or .pdf, or set `output` to png, jpg, svg or pdf"),
        ));
    }
    // An `output` that says another format than the path's extension is refused too, as a device
    // that does is: either way the file would not hold what its name says.
    if let (Some(want), Some(asked)) = (by_path, p.get("output").and_then(Value::as_str).and_then(PlotOutput::parse))
        && asked != want
    {
        return Err(bad(cmd, format!("`output` is {}, but the path asks for {}", asked.as_str(), want.as_str())));
    }
    let (Some(dev), Some(o)) = (dev, out.as_object_mut()) else {
        // EXPORTPDF writes PDF whatever `output` the call carries, with or without a device.
        let output = if cmd == "exportpdf" { Some(PlotOutput::Pdf) } else { by_path };
        if let (Some(want), Some(o)) = (output, out.as_object_mut()) {
            o.insert("output".into(), json!(want.as_str()));
        }
        return Ok(out);
    };
    o.remove("device");
    // A saved Model device supplies the resolution and the sheet, but it was not named in the
    // call: an explicit `output` (with no device named and no path extension) still picks the
    // format, as on main when Model had no device. A named device, a layout's saved device and
    // a path's extension decide as before.
    let explicit_output = p.get("output").and_then(Value::as_str).and_then(PlotOutput::parse);
    let saved_model_device = layout.is_none() && model_page.is_some() && given.is_none();
    // An `output` that names no format is refused when a saved Model device would otherwise
    // supply the format: it must not be silently ignored. EXPORTPDF ignores `output` and a
    // named device decides its own format.
    if cmd != "exportpdf"
        && saved_model_device
        && by_path.is_none()
        && let Some(raw) = p.get("output")
        && !raw.is_null()
        && raw.as_str().and_then(PlotOutput::parse).is_none()
    {
        return Err(bad(cmd, "`output` must be pdf, png, jpg or svg"));
    }
    let output = if cmd == "exportpdf" {
        PlotOutput::Pdf
    } else if let Some(want) = by_path.or_else(|| explicit_output.filter(|_| saved_model_device)) {
        want
    } else {
        dev.output
    };
    o.insert("output".into(), json!(output.as_str()));
    o.insert("resolution".into(), json!(dev.resolution));
    // A sheet sized by `width`/`height` (mm), with no paper named for it.
    let sized = match (p.get("width").and_then(Value::as_f64), p.get("height").and_then(Value::as_f64)) {
        (Some(w), Some(h)) if str_param(p, "paper").is_none() => Some((w, h)),
        _ => None,
    };
    let paper = match str_param(p, "paper") {
        Some(name) => match device_paper(&dev, name) {
            Some(pp) => Some(pp),
            None => {
                let known: Vec<&str> = dev.papers.iter().map(|x| x.name.as_str()).take(50).collect();
                return Err(bad(cmd, format!("plotter `{}` has no paper `{name}` (papers: {})", dev.name, known.join(", "))));
            }
        },
        // A layout keeps its page setup's paper; model space takes the device's default, unless
        // the plot gives its own sheet size or Model has a saved page setup.
        None if layout.is_none() && sized.is_none() && model_page.is_none() => dev.default_paper(),
        None => None,
    };
    // A system printer named for this plot, with no file asked for, gets the plotter's PDF, on
    // the paper by its name on that printer. A layout's printer alone (PUBLISH, a plot of the
    // layout as set up), a `path`, and EXPORTPDF write the PDF: paper only when asked for.
    let print = given.is_some() && str_param(p, "path").is_none();
    if dev.system && cmd == "plot" && print {
        o.insert("printer".into(), json!(dev.name));
        // The sheet is printed on the printer's paper of its size: a paper named, else a sheet
        // sized by `width`/`height`, else the layout's sheet (its paper's name first). A sheet
        // the printer has no paper of that size for is refused, even when a paper of the
        // printer has its name: the PDF page and the paper would not agree.
        let on = match (paper, sized) {
            (Some(pp), _) => Some(pp),
            (None, Some((w, h))) => printer_paper(&dev, "", w, h),
            (None, None) => layout.as_ref().or(model_page.as_ref()).and_then(|pg| printer_paper(&dev, &pg.paper, pg.width_mm, pg.height_mm)),
        };
        let Some(on) = on else {
            return Err(bad(cmd, format!("printer `{}` has no paper of the size asked for", dev.name)));
        };
        o.insert("printerPaper".into(), json!(on.name));
    }
    if let Some(pp) = paper {
        // A layout's offset turns with the named media. Device dimensions alone are always portrait.
        if layout.is_some() {
            o.insert("devicePaper".into(), json!(pp.name));
        }
        o.insert("width".into(), json!(pp.width));
        o.insert("height".into(), json!(pp.height));
        // The paper's margins belong to its stored portrait sheet; the plot draws on the sheet in
        // the orientation it names, so they turn to it (#1266).
        let landscape = p.get("landscape").and_then(Value::as_bool).unwrap_or_else(|| match &layout {
            Some(pg) => pg.landscape,
            None => match &model_page {
                Some(pg) => pg.landscape,
                None => dev.orientation == Orientation::Landscape,
            },
        });
        // Margins the plot gave itself (the Plot dialog's page setup) already bound the sheet as
        // it lies: a margin array given with the call wins over the device paper's, as in
        // PAGESETUP, and the sheet keeps a standard paper's name so the plot draws in its units
        // (inches on ANSI and ARCH sheets) and on the same sheet as the preview. A device paper
        // no standard size names (a printer's own paper) goes by its size. Without the plot's own
        // margins, the device paper's margins bound the printable area.
        if p.get("margins").and_then(Value::as_array).is_some_and(|m| m.len() == 4) {
            match cadcraft_render::paper::paper_size(&pp.name) {
                Some(ps) => {
                    o.insert("paper".into(), json!(ps.name));
                }
                None => {
                    o.remove("paper");
                }
            }
        } else {
            o.remove("paper");
            let [l, b, r, t] = pp.margins;
            o.insert("margins".into(), json!(if landscape { [t, l, b, r] } else { [l, b, r, t] }));
        }
        if p.get("landscape").is_none() && layout.is_none() && model_page.is_none() {
            o.insert("landscape".into(), json!(landscape));
        }
    }
    Ok(out)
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
    let tab = s.space().tab_name().to_string();
    set_plot_window(s, a, b, &tab)
}

/// The twist (radians) a plot of Model turns by (#3401): the Model tab's live view's, whatever tab
/// or viewport is active, else the saved view's. The Plot dialog squares its default window to it.
pub fn view_twist(s: &Session) -> f64 {
    let Ok(st) = s.state() else { return 0.0 };
    let turn = match st.live_model_view() {
        Some(v) => Drawing::model_plot_twist(v.twist, v.center),
        None => st.doc.active_model_view_twist(),
    };
    turn.map_or(0.0, |(t, _)| t)
}

/// A window's twist (degrees) in radians, as the plotter turns the drawing by it: within one turn,
/// and 0 where the plotter takes it for none, so the window and the drawing turn alike.
pub(crate) fn window_twist(degrees: f64) -> f64 {
    Drawing::model_plot_twist(degrees.rem_euclid(360.0).to_radians(), Vec2::ZERO).map_or(0.0, |(t, _)| t)
}

/// The twist (radians) of the view on screen, which a picked plot window is square to (#3401):
/// the active MSPACE viewport's, else the shown tab's. On a layout's sheet that is the sheet's,
/// whatever twist the Model tab has.
pub(crate) fn screen_twist(s: &Session) -> f64 {
    let t = s.state().map_or(0.0, |st| st.view().twist);
    if t.is_finite() { t } else { 0.0 }
}

/// Whether a plot window (in the frame of a view turned by `twist`) has an area a plot can use.
/// Turning leaves rounding of a few ulps of the coordinates, so a turned window's sides must also
/// clear that; an unturned one keeps the plain floor.
pub(crate) fn has_area(w: &Bounds2, twist: f64) -> bool {
    let size = w.min.x.abs().max(w.min.y.abs()).max(w.max.x.abs()).max(w.max.y.abs());
    let tol = if twist == 0.0 { 1e-9 } else { 1e-9_f64.max(4.0 * f64::EPSILON * size) };
    w.min.is_finite() && w.max.is_finite() && w.width() > tol && w.height() > tol && w.width().is_finite() && w.height().is_finite()
}

/// [`sheet_window`] when a plot can use it. A turned pick must have an area in its own view, where a
/// flat one would be widened by the turn. An unturned window may be as small as one a file stores.
pub(crate) fn sheet_area(a: Vec2, b: Vec2, twist: f64) -> Option<Bounds2> {
    let w = sheet_window(a, b, twist);
    let seen = twist == 0.0 || has_area(&Bounds2::new(a.rotate(twist), b.rotate(twist)), twist);
    let sized = |v: f64| v.is_finite() && v > 0.0;
    (seen && w.min.is_finite() && w.max.is_finite() && sized(w.width()) && sized(w.height())).then_some(w)
}

/// The rectangle of a layout's sheet around a window picked in a view turned by `twist` (radians).
/// A sheet plots unturned, so all that the picked window holds is inside.
pub fn sheet_window(a: Vec2, b: Vec2, twist: f64) -> Bounds2 {
    if twist == 0.0 {
        return Bounds2::new(a, b);
    }
    Bounds2::from_points(Bounds2::new(a.rotate(twist), b.rotate(twist)).corners().map(|p| p.rotate(-twist)))
}

/// Keep the window `a`..`b` for the Plot dialog, with the tab it was picked on: `first_tab` is the tab
/// of the first corner. When the shown tab is another by the second corner, no tab owns the window.
fn set_plot_window(s: &mut Session, a: Vec2, b: Vec2, first_tab: &str) -> Result<Value> {
    // The window as the view shows it; kept as its lower-left and upper-right corners.
    let t = screen_twist(s);
    let w = Bounds2::new(a.rotate(t), b.rotate(t));
    let (lo, hi) = (w.min.rotate(-t), w.max.rotate(-t));
    // The window must have an area on screen, and also in the window the plot rebuilds from these
    // corners and the twist in degrees, so PLOT never refuses a window kept here.
    let tp = window_twist(t.to_degrees());
    let rebuilt = Bounds2::new(lo.rotate(tp), hi.rotate(tp));
    if !(has_area(&w, t) && lo.is_finite() && hi.is_finite() && has_area(&rebuilt, tp)) {
        return Err(bad("plotwindow", "the window needs a width and a height"));
    }
    let now = s.space().tab_name().to_string();
    s.plot_window_tab = if now == first_tab { now } else { String::new() };
    s.plot_window = Some(([lo, hi], t));
    Ok(json!({ "window": [[lo.x, lo.y], [hi.x, hi.y]], "twist": t.to_degrees() }))
}

/// PLOTWINDOW: two corners picked in the drawing, with the window's rectangle following the cursor.
#[derive(Default)]
struct PlotWindowM {
    first: Option<Vec2>,
    /// The tab that was shown when the first corner was picked.
    first_tab: String,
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
                self.first_tab = s.space().tab_name().to_string();
                Ok(Step::Continue)
            }
            (Input::Point(p), Some(a)) => {
                set_plot_window(s, a, p, &self.first_tab)?;
                Ok(Step::Done)
            }
            (Input::Cancel, _) => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<cadcraft_doc::EntityKind> {
        let Some(a) = self.first else { return Vec::new() };
        // The rectangle as the view shows it: square to the screen in a turned view.
        let t = screen_twist(s);
        let (p, q) = (a.rotate(t), c.rotate(t));
        let corners = [p, Vec2::new(q.x, p.y), q, Vec2::new(p.x, q.y), p].map(|v| v.rotate(-t));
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

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("plotwindow", "Plot Window", run_plotwindow)
            .params("{p1: [x,y], p2: [x,y]} (typed: two corners): the window the Plot dialog's \"Window <\" plots, kept in the session with the twist of the view it was picked in; returns {window, twist (degrees)}: pass both to PLOT, as in a turned view the corners alone are another rectangle")
            .enabled(has_doc)
            .noundo()
            .interactive(|_| Ok(Box::new(PlotWindowM::default()))),
        CommandSpec::new("plottermanager", "Plotter Manager...", run_plottermanager)
            .menu(&["File", "Plotter Manager..."])
            .params(
                "{action?: list (default)|get|new|set|delete|load|save, name?: device, from?: device to copy (new), output?: pdf|png|jpg|svg, description?, resolution?: dpi, orientation?: portrait|landscape, defaultPaper?, paper?: {name, width, height (mm), margins?: [l,b,r,t] mm} (set: add or replace), removePaper?: name (set), text? (load), path? (save: native only; without it returns `text`)} (typed: option prompts)",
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

fn summary(c: &PlotterConfig) -> Value {
    json!({
        "name": c.name,
        "description": c.description,
        "output": c.output.as_str(),
        "builtin": is_builtin(&c.name),
        "system": c.system,
        "papers": c.papers.len(),
        "defaultPaper": c.default_paper,
    })
}

fn device_name(cmd: &str, p: &Value) -> Result<String> {
    let n = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`name` (a plotter name) is required"))?;
    Ok(n.chars().take(cadcraft_doc::MAX_PLOTTER_NAME).collect())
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
        c.output = o.as_str().and_then(PlotOutput::parse).ok_or_else(|| bad(cmd, "`output` must be pdf, png, jpg or svg"))?;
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
        let new = DevicePaper { name: name.into(), width: w, height: h, margins };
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

/// List, read, change, load, export and delete plotter configurations; any file is held to the automation roots.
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
        "get" => {
            let n = device_name(cmd, p)?;
            let c = named_device(&n).ok_or_else(|| unknown_device(cmd, &n))?;
            let mut v = serde_json::to_value(&c).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                o.insert("builtin".into(), json!(is_builtin(&c.name)));
                o.insert("system".into(), json!(c.system));
            }
            Ok(v)
        }
        "new" => {
            let name = device_name(cmd, p)?;
            if find_device(&name).is_some() {
                return Err(bad(cmd, format!("plotter `{name}` already exists")));
            }
            let file = cadcraft_doc::plotter_file_name(&name).ok_or_else(|| bad(cmd, "`name` is empty"))?;
            if (store().list)().unwrap_or_default().iter().any(|f| f.eq_ignore_ascii_case(&file)) {
                return Err(bad(cmd, format!("a plotter file `{file}` already exists")));
            }
            let mut c = match str_param(p, "from") {
                Some(f) => named_device(f).ok_or_else(|| unknown_device(cmd, f))?,
                None => {
                    // A copy of the built-in device for the output: the standard papers.
                    let output = match p.get("output") {
                        Some(o) => o.as_str().and_then(PlotOutput::parse).ok_or_else(|| bad(cmd, "`output` must be pdf, png, jpg or svg"))?,
                        None => PlotOutput::Pdf,
                    };
                    let (b, o, _) = BUILTIN.iter().find(|(_, o, _)| *o == output).copied().unwrap_or(("CADCraft PDF", PlotOutput::Pdf, ""));
                    builtin(b, o, "")
                }
            };
            c.name = name;
            c.description = String::new();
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
        other => Err(bad(cmd, format!("unknown action `{other}` (list, get, new, set, delete, load, save)"))),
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
            Stage::NewName => Prompt::new("Enter a name for the new plotter", Accept::TEXT).quoted_name(),
            Stage::NewOutput(_) => Prompt::new("Enter the output", KW).kw(&["Pdf", "PNg", "Jpg", "Svg"]).default("Pdf"),
            Stage::Delete => Prompt::new("Enter the plotter to delete", Accept::TEXT).quoted_name(),
            Stage::PaperDevice => Prompt::new("Enter the plotter to add a paper size to", Accept::TEXT).quoted_name(),
            Stage::PaperName(_) => Prompt::new("Enter the paper name", Accept::TEXT).quoted_name(),
            Stage::PaperSize(..) => Prompt::new("Enter the paper width,height in mm", Accept::TEXT),
        }
    }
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
                            s.echo(format!("{} ({}, {kind}, {} paper sizes)", c.name, c.output.as_str().to_uppercase(), c.papers.len()));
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
                let c = named_device(&n).ok_or_else(|| EngineError::Other(format!("Plotter \"{n}\" not found.")))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A Model plot without a device uses the device saved in Model's page setup, and keeps
    /// Model's saved sheet instead of the device's default paper; an explicit device wins.
    #[test]
    fn a_model_plot_uses_the_saved_model_device_and_sheet() {
        let mut s = Session::new();
        let a3 = cadcraft_render::paper_size("A3").unwrap();
        let saved = PageSetup {
            device: "CADCraft PNG".into(),
            paper: a3.name.into(),
            width_mm: a3.width_mm,
            height_mm: a3.height_mm,
            landscape: true,
            scale_to_fit: false,
            scale: 0.5,
            ..PageSetup::default()
        };
        s.doc_mut().unwrap().model_page = Some(saved.clone());
        let o = plot_options(&s, &json!({ "layout": "Model" }), "plot").unwrap();
        assert_eq!(o["output"], "png", "the saved Model device picks the output");
        assert_eq!(o["resolution"], 300);
        assert!(o.get("width").is_none() && o.get("paper").is_none(), "the saved sheet is kept: {o}");
        assert!(o.get("landscape").is_none(), "the saved orientation is kept: {o}");
        // An explicit device overrides the saved one, and names its own paper.
        let o = plot_options(&s, &json!({ "layout": "Model", "device": "CADCraft PDF", "paper": "A4" }), "plot").unwrap();
        assert_eq!(o["output"], "pdf");
        assert_eq!(o["width"], 210.0);
        // No saved Model setup: model space still takes the given device's default paper.
        let s = Session::new();
        let o = plot_options(&s, &json!({ "layout": "Model", "device": "CADCraft SVG" }), "plot").unwrap();
        assert_eq!(o["output"], "svg");
        assert!(o.get("width").is_some(), "device default paper: {o}");
    }

    /// A saved Model device is not named in the call, so an explicit `output` (with no device
    /// named and no path extension) still picks the format; a named device and a path's
    /// extension keep deciding as before.
    #[test]
    fn an_explicit_output_beats_the_saved_model_device() {
        let mut s = Session::new();
        let a4 = cadcraft_render::paper_size("A4").unwrap();
        let saved = |device: &str| PageSetup {
            device: device.into(),
            paper: a4.name.into(),
            width_mm: a4.width_mm,
            height_mm: a4.height_mm,
            ..PageSetup::default()
        };
        s.doc_mut().unwrap().model_page = Some(saved("CADCraft PDF"));
        let o = plot_options(&s, &json!({ "layout": "Model", "output": "png" }), "plot").unwrap();
        assert_eq!(o["output"], "png", "the explicit output is kept over the saved PDF device: {o}");
        assert_eq!(o["resolution"], 300, "the saved device still gives its resolution: {o}");
        // Without an explicit output the saved device decides.
        let o = plot_options(&s, &json!({ "layout": "Model" }), "plot").unwrap();
        assert_eq!(o["output"], "pdf");
        // A device named in the call still decides.
        let o = plot_options(&s, &json!({ "layout": "Model", "device": "CADCraft PNG", "output": "svg" }), "plot").unwrap();
        assert_eq!(o["output"], "png", "a named device decides: {o}");
        // A path with an extension still decides.
        let o = plot_options(&s, &json!({ "layout": "Model", "path": "out.png" }), "plot").unwrap();
        assert_eq!(o["output"], "png", "a path extension decides: {o}");
        // The other way round: a saved PNG device does not turn an explicit svg into PNG.
        s.doc_mut().unwrap().model_page = Some(saved("CADCraft PNG"));
        let o = plot_options(&s, &json!({ "layout": "Model", "output": "svg" }), "plot").unwrap();
        assert_eq!(o["output"], "svg", "the explicit output is kept over the saved PNG device: {o}");
    }

    /// An `output` naming no format is refused when a saved Model device would otherwise supply
    /// the format; a named device and EXPORTPDF are not affected.
    #[test]
    fn an_unknown_output_is_refused_with_a_saved_model_device() {
        let mut s = Session::new();
        let a4 = cadcraft_render::paper_size("A4").unwrap();
        s.doc_mut().unwrap().model_page = Some(PageSetup {
            device: "CADCraft PNG".into(),
            paper: a4.name.into(),
            width_mm: a4.width_mm,
            height_mm: a4.height_mm,
            ..PageSetup::default()
        });
        let e = plot_options(&s, &json!({ "layout": "Model", "output": "xyz" }), "plot").unwrap_err().to_string();
        assert!(e.contains("output"), "{e}");
        // A named device decides its own format, and EXPORTPDF always writes PDF.
        let o = plot_options(&s, &json!({ "layout": "Model", "device": "CADCraft PDF", "output": "xyz" }), "plot").unwrap();
        assert_eq!(o["output"], "pdf");
        let o = plot_options(&s, &json!({ "layout": "Model", "output": "xyz" }), "exportpdf").unwrap();
        assert_eq!(o["output"], "pdf");
        // Without a saved Model device the `output` is passed on for the io layer to reject.
        let s = Session::new();
        assert_eq!(plot_options(&s, &json!({ "layout": "Model", "output": "xyz" }), "plot").unwrap()["output"], "xyz");
    }

    /// The current tab's saved Model device belongs to that Model sheet, not to a multi-sheet
    /// `layouts` request (which must keep default PDF output).
    #[test]
    fn a_multi_layout_plot_does_not_inherit_the_model_device() {
        let mut s = Session::new();
        let a4 = cadcraft_render::paper_size("A4").unwrap();
        s.doc_mut().unwrap().model_page = Some(PageSetup {
            device: "CADCraft PNG".into(),
            paper: a4.name.into(),
            width_mm: a4.width_mm,
            height_mm: a4.height_mm,
            ..PageSetup::default()
        });
        // No sheet selection: the current Model tab keeps its saved device.
        let o = plot_options(&s, &json!({}), "plot").unwrap();
        assert_eq!(o["output"], "png", "the current Model tab uses its saved device: {o}");
        // A multi-layout request is not the Model sheet: no PNG device, resolution or paper.
        let o = plot_options(&s, &json!({ "layouts": ["Layout1", "Layout2"] }), "plot").unwrap();
        assert!(o.get("output").is_none() && o.get("resolution").is_none(), "multi-layout must not inherit the Model device: {o}");
        let o = plot_options(&s, &json!({ "layouts": "all" }), "plot").unwrap();
        assert!(o.get("output").is_none(), "`all` is not the Model sheet: {o}");
        // A single layout named in `layouts` resolves that layout, which has no saved device.
        let o = plot_options(&s, &json!({ "layouts": ["Layout1"] }), "plot").unwrap();
        assert!(o.get("output").is_none(), "Layout1 has no saved device: {o}");
    }

    /// A drawing CADCraft saves writes the default Model page setup (ANSI A here) into its DXF.
    /// Reading it back must not make `plot {layout: Model, device: CADCraft PNG}` pick that
    /// sheet: as on main (and before saving) the named device's default paper (A4) is used.
    /// An explicit Apply to Model setup still survives the save.
    #[test]
    fn a_saved_drawing_plots_model_on_the_given_device_default_paper() {
        let mut s = Session::new();
        s.cmdline("line 0,0 100,50").unwrap();
        s.cmdline("").unwrap();
        let before = plot_options(&s, &json!({ "layout": "Model", "device": "CADCraft PNG" }), "plot").unwrap();
        assert_eq!((before["width"].as_f64(), before["height"].as_f64()), (Some(210.0), Some(297.0)), "fresh drawing: the device's A4: {before}");
        // Save (the DXF writer stores the default Model page setup) and reopen.
        let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
        let reopened = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
        assert!(reopened.model_page.is_some(), "the file carries a Model page setup");
        let mut s2 = Session::new();
        s2.open_drawing(reopened, "saved.dxf", None);
        let after = plot_options(&s2, &json!({ "layout": "Model", "device": "CADCraft PNG" }), "plot").unwrap();
        assert_eq!(
            (after["width"].as_f64(), after["height"].as_f64()),
            (Some(210.0), Some(297.0)),
            "reopened: still the device's A4, not the file's ANSI A: {after}"
        );
        assert_eq!(after["landscape"], json!(true));
        // A Model plot style table only (already in the file) does not make the default sheet a choice.
        s.execute("pagesetup", &json!({ "layout": "Model", "plotStyleTable": "monochrome.ctb" })).unwrap();
        let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
        let reopened = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
        let mut s3 = Session::new();
        s3.open_drawing(reopened, "styled.dxf", None);
        let styled = plot_options(&s3, &json!({ "layout": "Model", "device": "CADCraft PNG" }), "plot").unwrap();
        assert_eq!((styled["width"].as_f64(), styled["height"].as_f64()), (Some(210.0), Some(297.0)), "{styled}");
        // An explicit Apply to Model setup is kept across the save.
        s.execute("modelpagesetup", &json!({ "paper": "A3", "device": "CADCraft PNG", "landscape": true, "scaleToFit": false, "scale": 0.5 }))
            .unwrap();
        let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
        let reopened = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
        let mut s4 = Session::new();
        s4.open_drawing(reopened, "applied.dxf", None);
        let saved = plot_options(&s4, &json!({ "layout": "Model" }), "plot").unwrap();
        assert_eq!(saved["output"], "png", "the saved Model device survives the save: {saved}");
        assert!(saved.get("width").is_none(), "the saved A3 sheet is kept: {saved}");
    }

    /// A plot that brings its own margins (the Plot dialog's page setup) keeps them over the
    /// device paper's, and a standard paper keeps its name so the plot draws in the paper's
    /// units: 10 drawing units on ANSI A are 10 inches, not 10 mm.
    #[test]
    fn the_plots_own_margins_and_a_standard_paper_name_win_over_the_device_paper() {
        let s = Session::new();
        let ansi = cadcraft_render::paper_size("ANSI A").unwrap();
        let o = plot_options(
            &s,
            &json!({ "layout": "Model", "device": "CADCraft PNG", "paper": ansi.name, "margins": [12.0, 13.0, 14.0, 15.0], "fit": false, "scale": 1.0 }),
            "plot",
        )
        .unwrap();
        assert_eq!(o["paper"], json!(ansi.name), "the standard paper name is kept: {o}");
        assert_eq!(o["margins"], json!([12.0, 13.0, 14.0, 15.0]), "the plot's own margins win: {o}");
        assert_eq!((o["width"].as_f64(), o["height"].as_f64()), (Some(ansi.width_mm), Some(ansi.height_mm)));
        let imperial = cadcraft_doc::Drawing::new_imperial();
        let page = cadcraft_io::pdf::page_for(&imperial, &cadcraft_doc::Space::Model, &cadcraft_io::PdfOptions::from_json(&o)).unwrap();
        assert_eq!((page.paper.as_str(), page.paper_mm), (ansi.name, Some(false)), "ANSI A keeps inches: {page:?}");
        assert!((cadcraft_render::paper::page_unit_mm(&imperial, &page) - 25.4).abs() < 1e-9);
        // Without margins of its own, the device paper's margins bound the plot as before.
        let o = plot_options(&s, &json!({ "layout": "Model", "device": "CADCraft PNG", "paper": ansi.name }), "plot").unwrap();
        assert!(o.get("paper").is_none() && o.get("margins").is_some(), "device margins by size: {o}");
    }

    /// On an inch drawing, unticking only "Center the plot" and pressing Apply to Model gives a
    /// page of the legacy default's shape; it is the user's choice and survives saving, while
    /// the old default page an earlier CADCraft wrote into files reads back as no saved setup.
    #[test]
    fn unticking_centre_on_an_inch_drawing_is_kept_and_a_legacy_file_page_is_not() {
        let mut s = Session::new();
        s.open_drawing(cadcraft_doc::Drawing::new_imperial(), "inch.dxf", None);
        let ansi = cadcraft_render::paper_size("ANSI A").unwrap();
        s.execute(
            "modelpagesetup",
            &json!({
                "device": "None", "paper": ansi.name, "margins": [6.35, 6.35, 6.35, 6.35], "landscape": true,
                "lineweights": true, "plotTransparency": false, "plotStyleTable": "None", "center": false,
                "plotArea": "extents", "scaleToFit": true, "displayPlotStyles": false
            }),
        )
        .unwrap();
        let d = s.doc().unwrap();
        assert!(cadcraft_render::paper::is_legacy_default_model_page(d.model_page.as_ref().unwrap()), "same shape as the old default");
        assert!(!cadcraft_render::paper::model_page(d).center, "the unticked centring is kept, not the default's");
        let dxf = cadcraft_io::write_dxf(d);
        let reopened = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
        assert!(!cadcraft_render::paper::model_page(&reopened).center, "the explicit centring survives save and reopen");
        // A file an earlier CADCraft wrote with no saved Model setup: the old default page.
        let mut old = cadcraft_doc::Drawing::new_imperial();
        old.model_page = Some(cadcraft_doc::PageSetup { plot_area: "extents".into(), scale_to_fit: true, ..cadcraft_doc::PageSetup::default() });
        let dxf = cadcraft_io::write_dxf(&old);
        let old_read = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
        let page = cadcraft_render::paper::model_page(&old_read);
        assert!(page.center, "the old default page is no saved setup: Model starts centred");
        assert_eq!(page.paper, ansi.name, "on the drawing's default ANSI A sheet");
        // A plot of that file with a named device still gets the device's default paper.
        let mut s_old = Session::new();
        s_old.open_drawing(old_read, "old.dxf", None);
        let o = plot_options(&s_old, &json!({ "layout": "Model", "device": "CADCraft PNG" }), "plot").unwrap();
        assert_eq!((o["width"].as_f64(), o["height"].as_f64()), (Some(210.0), Some(297.0)), "{o}");
    }
}
