//! System printers as plot devices, through the shared `craft-print` spooler (storytold/craft-libs#4859).
//!
//! `craft-print` lists the printers and submits the job; this module only turns each printer into
//! a [`PlotterConfig`] with its papers and printable areas, and names the paper of a job:
//!
//! - **CUPS (macOS, Linux):** queues with a local PPD read it directly via `craft_print::cups::parse_ppd_media`
//!   (keeping saved `PageSize` labels, nickname, and `ImageableArea` margins offline). Queues without
//!   a local PPD (driverless IPP Everywhere / AirPrint queues) ask `craft_print::cups::media_catalog`
//!   and `paper_margins` in parallel with bounded worker threads under one shared listing time budget.
//!   A queue's last answer is kept for a minute, and a listing goes on with the printable areas
//!   still missing from it.
//!   The job names its paper with the queue's own keyword as the `media` option.
//! - **Windows:** the driver's default paper and printable area (`craft_print::rgb::page`), then
//!   the standard sizes. The job is sent at its exact size, so craft-print picks the driver's
//!   paper of the sheet's size, or refuses the job when the driver has none.
//!
//! The PDF is the one the PDF plotter wrote for the chosen paper, so it is always sent unscaled:
//! the plot's scale is already applied. The parsers take text, so they are tested without a
//! printer. The PPD reading comes from storytold/cadcraft#755 by aldozar.

use cadcraft_doc::{DevicePaper, Orientation, PlotOutput, PlotterConfig};

/// Most printers listed.
#[cfg(all(any(unix, windows), not(target_arch = "wasm32")))]
const MAX_PRINTERS: usize = 64;
/// Largest PPD file read (bytes).
#[cfg(all(unix, not(target_arch = "wasm32")))]
const MAX_PPD: u64 = 4 << 20;
/// Most concurrent worker threads probing driverless CUPS queues during one listing.
#[cfg(all(unix, not(target_arch = "wasm32")))]
const MAX_CUPS_PROBES: usize = 4;
/// Most copies of one job.
pub const MAX_COPIES: u32 = 999;
/// PostScript points per millimetre.
const PT_PER_MM: f64 = 72.0 / 25.4;
/// How far apart two paper sides may be (mm) and still be the same size.
const SAME_SIZE_MM: f64 = 1.0;

/// A paper size of a PPD: its option keyword, the name shown, size and printable area (points).
#[derive(Clone, Debug, PartialEq)]
pub struct PpdPaper {
    pub keyword: String,
    pub name: String,
    pub width: f64,
    pub height: f64,
    /// Printable area: lower-left x, y and upper-right x, y (points). `None` while it is not
    /// known: a driverless queue's paper whose margins have not been read yet.
    pub imageable: Option<[f64; 4]>,
}

/// What a PPD says about a printer's papers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ppd {
    pub nick_name: String,
    /// The default paper's keyword.
    pub default_size: String,
    pub papers: Vec<PpdPaper>,
}

/// The name a paper is shown with: its label, else its keyword; a borderless variant
/// (`Letter.Fullbleed`) says so.
fn paper_name(keyword: &str, label: &str) -> String {
    let (base, borderless) = match keyword.strip_suffix(".Fullbleed") {
        Some(b) => (b, true),
        None => (keyword, false),
    };
    let shown = if label.is_empty() { base } else { label.trim_end_matches(" (Borderless)").trim_end_matches(" Borderless") };
    // Within a device's name limit as it is, so the name a device lists is the one a job finds,
    // and a long borderless name keeps its suffix.
    let suffix = if borderless { " (borderless)" } else { "" };
    let budget = cadcraft_doc::MAX_PLOTTER_NAME - suffix.chars().count();
    let shown: String = shown.trim().chars().filter(|c| !c.is_control()).take(budget).collect();
    format!("{}{suffix}", shown.trim_end())
}

fn numbers<const N: usize>(value: &str) -> Option<[f64; N]> {
    let mut values = value.split_whitespace().filter_map(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite());
    let mut result = [0.; N];
    for n in &mut result {
        *n = values.next()?;
    }
    values.next().is_none().then_some(result)
}

/// Keep the PageSize order and labels used by saved setups. A dimension-only entry
/// can add a choice, but must never take an existing name away from a PageSize.
pub fn parse_ppd(text: &str) -> Ppd {
    use std::collections::HashMap;
    let mut ppd = Ppd::default();
    let mut pages = Vec::new();
    let mut extra = Vec::new();
    let mut areas = HashMap::new();
    // craft-print is native only and its catalog may be shorter than MAX_DEVICE_PAPERS.
    #[cfg(not(target_arch = "wasm32"))]
    let mut dimensions: HashMap<_, _> =
        craft_print::cups::parse_ppd_media(text).sizes.into_iter().map(|s| (s.key.to_ascii_lowercase(), [s.width, s.height])).collect();
    #[cfg(target_arch = "wasm32")]
    let mut dimensions = HashMap::new();
    for line in text.lines() {
        let Some((head, value)) = line.split_once(':') else { continue };
        let value = value.trim().trim_matches('"').trim();
        let (key, option) = head.split_once(char::is_whitespace).unwrap_or((head, ""));
        let (name, label) = option.split_once('/').unwrap_or((option, ""));
        let name = name.trim();
        match key {
            "*NickName" => ppd.nick_name = value.into(),
            "*DefaultPageSize" => ppd.default_size = value.into(),
            _ if name.is_empty() => continue,
            "*PageSize" => pages.push((name, label.trim())),
            "*PaperDimension" => {
                if let std::collections::hash_map::Entry::Vacant(slot) = dimensions.entry(name.to_ascii_lowercase())
                    && let Some([w, h]) = numbers(value)
                    && w > 0.
                    && h > 0.
                {
                    slot.insert([w, h]);
                }
                extra.push((name, label.trim()));
            }
            "*ImageableArea" => {
                if let Some(area) = numbers(value) {
                    areas.entry(name.to_ascii_lowercase()).or_insert(area);
                }
            }
            _ => {}
        }
    }
    for (keyword, label) in pages.into_iter().chain(extra) {
        let key = keyword.to_ascii_lowercase();
        let Some([width, height]) = dimensions.remove(&key) else { continue };
        // A paper the PPD gives no printable area for has no margins, as before: the PPD was read.
        let imageable = Some(areas.remove(&key).unwrap_or([0.0, 0.0, width, height]));
        ppd.papers.push(PpdPaper { name: paper_name(keyword, label), imageable, keyword: keyword.into(), width, height });
    }
    ppd
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
fn catalog_papers(catalog: craft_print::cups::MediaCatalog) -> Ppd {
    let papers = catalog
        .sizes
        .into_iter()
        .take(cadcraft_doc::MAX_DEVICE_PAPERS)
        .map(|size| PpdPaper {
            name: paper_name(&size.key, if size.label == size.key { "" } else { &size.label }),
            keyword: size.key,
            width: size.width,
            height: size.height,
            imageable: None,
        })
        .collect();
    Ppd { default_size: catalog.default.unwrap_or_default(), papers, ..Ppd::default() }
}

/// The PPD keyword of the paper called `paper` (any case), as [`printer_config`] named it.
pub fn ppd_keyword<'a>(ppd: &'a Ppd, paper: &str) -> Option<&'a str> {
    ppd.papers.iter().find(|p| p.name.eq_ignore_ascii_case(paper.trim())).map(|p| p.keyword.as_str())
}

/// The device for a printer: PDF in, printed by the system.
fn system_device(name: &str, description: &str, default_paper: String, papers: Vec<DevicePaper>) -> PlotterConfig {
    PlotterConfig {
        name: name.to_string(),
        description: if description.trim().is_empty() { "System printer".to_string() } else { description.to_string() },
        output: PlotOutput::Pdf,
        resolution: 300,
        orientation: Orientation::Landscape,
        default_paper,
        papers,
        system: true,
    }
    .sanitized()
}

/// The device a CUPS queue becomes, with the PPD's papers. `description` is the spooler's name
/// for the printer; empty, the PPD's nickname. A paper without a printable area has unknown
/// margins.
pub fn printer_config(name: &str, description: &str, ppd: &Ppd) -> PlotterConfig {
    let papers: Vec<DevicePaper> = ppd
        .papers
        .iter()
        .map(|p| {
            let margins =
                p.imageable.map(|[llx, lly, urx, ury]| [llx / PT_PER_MM, lly / PT_PER_MM, (p.width - urx) / PT_PER_MM, (p.height - ury) / PT_PER_MM]);
            DevicePaper { name: p.name.clone(), width: p.width / PT_PER_MM, height: p.height / PT_PER_MM, margins }
        })
        .collect();
    let default_paper = ppd.papers.iter().find(|p| p.keyword.eq_ignore_ascii_case(&ppd.default_size)).map(|p| p.name.clone()).unwrap_or_default();
    let description = if description.trim().is_empty() { ppd.nick_name.as_str() } else { description };
    system_device(name, description, default_paper, papers)
}

/// The device a Windows printer becomes: the driver's default paper, `paper` (width and height
/// in points) with its `printable` area (x, y, width, height in points from the top-left), named
/// like the standard size it matches, then the other standard sizes.
pub fn windows_config(name: &str, paper: (f64, f64), printable: (f64, f64, f64, f64)) -> PlotterConfig {
    let (w, h) = (paper.0 / PT_PER_MM, paper.1 / PT_PER_MM);
    let (x, y, pw, ph) = (printable.0 / PT_PER_MM, printable.1 / PT_PER_MM, printable.2 / PT_PER_MM, printable.3 / PT_PER_MM);
    // Left, bottom, right, top; a printable area outside the sheet is no margin.
    let margins = [x, h - y - ph, w - x - pw, y].map(|m| if m.is_finite() { m.max(0.0) } else { 0.0 });
    let (short, long) = (w.min(h), w.max(h));
    let same = |s: &cadcraft_render::PaperSize| (s.width_mm - short).abs() <= SAME_SIZE_MM && (s.height_mm - long).abs() <= SAME_SIZE_MM;
    let standard = cadcraft_render::PAPER_SIZES.iter().find(|s| same(s));
    let default_name = standard.map_or_else(|| format!("Printer default ({short:.0} x {long:.0} mm)"), |s| s.name.to_string());
    // The sheet as the driver gives it: a landscape one is stored turned, with its margins.
    let mut papers = vec![DevicePaper { name: default_name.clone(), width: w, height: h, margins: Some(margins) }];
    papers.extend(cadcraft_render::PAPER_SIZES.iter().filter(|s| !same(s)).map(|s| DevicePaper {
        name: s.name.into(),
        width: s.width_mm,
        height: s.height_mm,
        margins: Some(s.margins_mm()),
    }));
    system_device(name, "", default_name, papers)
}

/// Base CUPS queue name, rejecting paths and control characters. An instance (`queue/instance`)
/// shares its queue's PPD.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn valid_queue(printer: &str) -> Option<&str> {
    let queue = printer.split('/').next()?;
    (!queue.is_empty() && !queue.starts_with('.') && !queue.contains(['\\', '\0'])).then_some(queue)
}

/// Fast local PPD path: reads `/etc/cups/ppd/<queue>.ppd` directly without starting `lpstat` or
/// `lpoptions`. Returns `None` for driverless queues (no PPD, unreadable, oversized, or empty).
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn local_ppd(printer: &str) -> Option<Ppd> {
    use std::io::Read;
    let queue = valid_queue(printer)?;
    let path = std::path::Path::new("/etc/cups/ppd").join(format!("{queue}.ppd"));
    let file = std::fs::File::open(&path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_PPD + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_PPD {
        return None;
    }
    let ppd = parse_ppd(&craft_print::ppd_text(&bytes));
    (!ppd.papers.is_empty()).then_some(ppd)
}

/// Tracks driverless CUPS queues whose background discovery thread is still running, so a stuck
/// queue is not spawned again on later refreshes until its thread finishes.
#[cfg(all(unix, not(target_arch = "wasm32")))]
struct CupsInFlight {
    key: String,
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
impl CupsInFlight {
    fn pool() -> std::sync::MutexGuard<'static, Vec<String>> {
        use std::sync::{Mutex, PoisonError};
        static OUT: Mutex<Vec<String>> = Mutex::new(Vec::new());
        OUT.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn claim(key: &str) -> Option<Self> {
        let mut out = Self::pool();
        if out.iter().any(|k| k == key) {
            return None;
        }
        out.push(key.to_string());
        Some(Self { key: key.to_string() })
    }
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
impl Drop for CupsInFlight {
    fn drop(&mut self) {
        Self::pool().retain(|k| *k != self.key);
    }
}

/// The queues whose catalog was asked for, the one asked longest ago first: a listing asks the
/// queues nobody asked (or asked longest ago) first, so slow or silent queues that take the whole
/// time budget do not keep the later ones from ever being asked.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn catalog_asked() -> std::sync::MutexGuard<'static, std::collections::VecDeque<String>> {
    use std::{
        collections::VecDeque,
        sync::{Mutex, PoisonError},
    };
    static ASKED: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Note that the catalog of `name` is being asked for now, whatever the answer will be.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn note_catalog_asked(name: &str) {
    let mut asked = catalog_asked();
    asked.retain(|n| n != name);
    if asked.len() == MAX_PRINTERS {
        asked.pop_front();
    }
    asked.push_back(name.to_string());
}

/// `names` with the never asked first, then the one asked longest ago; equals keep their order.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn least_recently_asked_first(mut names: Vec<String>) -> Vec<String> {
    let asked = catalog_asked();
    names.sort_by_key(|name| asked.iter().position(|n| n == name).map_or(0, |i| i + 1));
    names
}

/// A late catalog is useful on the next refresh. Keep only the most recent
/// successful answer for each queue, never more queues than one printer list.
#[cfg(all(unix, not(target_arch = "wasm32")))]
struct CachedCatalog {
    name: String,
    received: std::time::Instant,
    ppd: Ppd,
    /// Sheets (keyword and size) whose printable area the printer did not give while this answer
    /// is kept: they are not asked again, so the sheets after them get their turn.
    no_margins: Vec<(String, f64, f64)>,
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
impl CachedCatalog {
    fn entries() -> std::sync::MutexGuard<'static, std::collections::VecDeque<Self>> {
        use std::{
            collections::VecDeque,
            sync::{Mutex, PoisonError},
            time::Duration,
        };
        static CACHE: Mutex<VecDeque<CachedCatalog>> = Mutex::new(VecDeque::new());
        let mut entries = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|entry| entry.received.elapsed() < Duration::from_secs(60));
        entries
    }

    fn get(name: &str) -> Option<Ppd> {
        Self::entries().iter().find(|e| e.name == name).map(|e| e.ppd.clone())
    }

    fn save(name: &str, mut ppd: Ppd) {
        let mut entries = Self::entries();
        let mut no_margins = Vec::new();
        // Catalogs arrive before margin probes, which may never finish. Match by
        // driver keyword and geometry, since the order and labels can change.
        if let Some(previous) = entries.iter().find(|e| e.name == name) {
            let sheets: std::collections::HashMap<_, _> = previous.ppd.papers.iter().map(|p| (p.keyword.as_str(), p)).collect();
            for paper in &mut ppd.papers {
                if paper.imageable.is_none()
                    && let Some(old) = sheets.get(paper.keyword.as_str())
                    && (paper.width, paper.height) == (old.width, old.height)
                {
                    paper.imageable = old.imageable;
                }
            }
            no_margins = previous
                .no_margins
                .iter()
                .filter(|(key, w, h)| ppd.papers.iter().any(|p| p.keyword == *key && (p.width, p.height) == (*w, *h)))
                .cloned()
                .collect();
        }
        entries.retain(|e| e.name != name);
        if entries.len() == MAX_PRINTERS {
            entries.pop_front();
        }
        entries.push_back(Self { name: name.into(), received: std::time::Instant::now(), ppd, no_margins });
    }

    /// The sheets of `name` whose printable area is still to be asked for.
    fn sheets_to_measure(name: &str) -> Vec<PpdPaper> {
        let entries = Self::entries();
        let Some(entry) = entries.iter().find(|e| e.name == name) else { return Vec::new() };
        let given_up = |p: &PpdPaper| entry.no_margins.iter().any(|(key, w, h)| *key == p.keyword && (*w, *h) == (p.width, p.height));
        entry.ppd.papers.iter().filter(|p| p.imageable.is_none() && !given_up(p)).cloned().collect()
    }

    /// Keep what the printer said about the printable area of `sheet` (margins: left, bottom,
    /// right, top): the area, or that it has none to give. The sheet is found by keyword and size,
    /// as the answer may come after the catalog was replaced.
    fn record_margins(name: &str, sheet: &PpdPaper, margins: Option<[f64; 4]>) {
        let mut entries = Self::entries();
        let Some(entry) = entries.iter_mut().find(|e| e.name == name) else { return };
        match margins {
            Some([l, b, r, t]) => {
                if let Some(paper) =
                    entry.ppd.papers.iter_mut().find(|p| p.keyword == sheet.keyword && (p.width, p.height) == (sheet.width, sheet.height))
                {
                    paper.imageable = Some([l, b, sheet.width - r, sheet.height - t]);
                }
            }
            None => entry.no_margins.push((sheet.keyword.clone(), sheet.width, sheet.height)),
        }
    }
}

/// Dispatch every catalog before margin work. Keep the queue claimed through both
/// stages, including any call still in progress when the listing stops waiting. A queue with a
/// catalog kept from an earlier listing goes straight to its margins, after the catalogs of the
/// others; the catalogs are asked in the order of [`least_recently_asked_first`].
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn probe_driverless_queues<F, M>(
    queues: &[String],
    budget: std::time::Duration,
    max_threads: usize,
    fetch_catalog: F,
    fetch_margin: M,
) -> std::collections::HashMap<String, Ppd>
where
    F: Fn(&str) -> craft_print::cups::MediaCatalog + Send + Sync + 'static,
    M: Fn(&str, &str, f64, f64) -> Option<[f64; 4]> + Send + Sync + 'static,
{
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, PoisonError, mpsc};
    use std::time::Instant;

    enum Probe {
        Catalog(String),
        Margins(CupsInFlight),
    }

    let deadline = Instant::now() + budget;
    let (known, unknown): (Vec<String>, Vec<String>) =
        queues.iter().filter(|q| valid_queue(q).is_some()).cloned().partition(|q| CachedCatalog::get(q).is_some());
    let mut tasks: VecDeque<Probe> = least_recently_asked_first(unknown).into_iter().map(Probe::Catalog).collect();
    tasks.extend(known.iter().filter_map(|q| CupsInFlight::claim(q)).map(Probe::Margins));
    let pending = Arc::new(Mutex::new(tasks));
    let fetch_catalog = Arc::new(fetch_catalog);
    let fetch_margin = Arc::new(fetch_margin);
    // The last sender dropping wakes the caller if all workers finish early.
    let (tx, rx) = mpsc::channel::<()>();
    for _ in 0..queues.len().min(max_threads.max(1)) {
        let pending = Arc::clone(&pending);
        let fetch_catalog = Arc::clone(&fetch_catalog);
        let fetch_margin = Arc::clone(&fetch_margin);
        let tx = tx.clone();
        let _ = std::thread::Builder::new().name("cups-media".into()).spawn(move || {
            let _alive = tx;
            while Instant::now() < deadline {
                let next = pending.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
                match next {
                    Some(Probe::Catalog(name)) => {
                        let Some(guard) = CupsInFlight::claim(&name) else { continue };
                        note_catalog_asked(&name);
                        let ppd = catalog_papers(fetch_catalog(&name));
                        if !ppd.papers.is_empty() {
                            CachedCatalog::save(&name, ppd);
                            let mut tasks = pending.lock().unwrap_or_else(PoisonError::into_inner);
                            if Instant::now() < deadline {
                                tasks.push_back(Probe::Margins(guard));
                            }
                        }
                    }
                    Some(Probe::Margins(guard)) => {
                        let name = &guard.key;
                        // Only the sheets neither measured nor given up on while the catalog is
                        // kept, so each listing goes on where the last one ran out of time.
                        for sheet in CachedCatalog::sheets_to_measure(name) {
                            if Instant::now() >= deadline {
                                break;
                            }
                            let margins = fetch_margin(name, &sheet.keyword, sheet.width, sheet.height);
                            CachedCatalog::record_margins(name, &sheet, margins);
                        }
                    }
                    None => break,
                }
            }
        });
    }
    drop(tx);
    let _ = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    // A worker still inside CUPS may own the queue for much longer. Release
    // claims for margin work that no worker picked up before the deadline.
    pending.lock().unwrap_or_else(PoisonError::into_inner).clear();
    queues.iter().filter_map(|name| CachedCatalog::get(name).map(|ppd| (name.clone(), ppd))).collect()
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
struct CupsDiscover<L, F, M> {
    local: L,
    catalog: F,
    margin: M,
}

/// Lists CUPS queues: fast local PPD first, then parallel driverless discovery under one `budget`.
/// Leaves a queue visible even when discovery found no fixed sheets.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn list_cups_printers<L, F, M>(
    queues: &[craft_print::Printer],
    budget: std::time::Duration,
    max_threads: usize,
    discover: CupsDiscover<L, F, M>,
) -> Vec<PlotterConfig>
where
    L: Fn(&str) -> Option<Ppd>,
    F: Fn(&str) -> craft_print::cups::MediaCatalog + Send + Sync + 'static,
    M: Fn(&str, &str, f64, f64) -> Option<[f64; 4]> + Send + Sync + 'static,
{
    let mut ppds: Vec<Option<Ppd>> = queues.iter().map(|p| (discover.local)(&p.name)).collect();
    let driverless: Vec<String> = queues.iter().zip(&ppds).filter(|(_, ppd)| ppd.is_none()).map(|(p, _)| p.name.clone()).collect();
    if !driverless.is_empty() {
        let mut probed = probe_driverless_queues(&driverless, budget, max_threads, discover.catalog, discover.margin);
        for (p, slot) in queues.iter().zip(&mut ppds) {
            if slot.is_none() {
                *slot = probed.remove(&p.name);
            }
        }
    }
    queues.iter().zip(ppds).map(|(p, ppd)| printer_config(&p.name, &p.description, &ppd.unwrap_or_default())).collect()
}

/// Paper lookup when submitting a CUPS job: fast local PPD first, then a recent catalog or `media_catalog` without
/// probing margins or sharing the listing's in-flight lock.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn queue_papers_for_job<L, F>(printer: &str, local: L, fetch_catalog: F) -> Option<Ppd>
where
    L: Fn(&str) -> Option<Ppd>,
    F: Fn(&str) -> craft_print::cups::MediaCatalog,
{
    if let Some(ppd) = local(printer) {
        return Some(ppd);
    }
    valid_queue(printer)?;
    Some(CachedCatalog::get(printer).unwrap_or_else(|| catalog_papers(fetch_catalog(printer))))
}

/// The device for one printer craft-print listed.
#[cfg(any(windows, all(unix, test, not(target_arch = "wasm32"))))]
fn device(p: &craft_print::Printer) -> Option<PlotterConfig> {
    #[cfg(unix)]
    {
        list_cups_printers(
            std::slice::from_ref(p),
            DRIVER_WAIT,
            1,
            CupsDiscover { local: local_ppd, catalog: craft_print::cups::media_catalog, margin: craft_print::cups::paper_margins },
        )
        .into_iter()
        .next()
    }
    #[cfg(windows)]
    {
        // A driver can take as long as it likes (a network printer asleep): it gets a while.
        let name = p.name.clone();
        let page = bounded(&p.name, DRIVER_WAIT, move || craft_print::rgb::page(&name, None).ok())??;
        Some(windows_config(&p.name, page.paper, page.printable))
    }
}

/// Longest a Windows driver is waited for per printer, and the single shared budget for all
/// driverless CUPS queue catalog and margin probes during one listing.
#[cfg(all(any(unix, windows), not(target_arch = "wasm32")))]
const DRIVER_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// `ask()` for the printer `key`, on its own thread, given up after `wait`. A printer whose
/// thread is still out (stuck in its driver) isn't asked again until that thread ends, so a
/// stuck driver neither holds up the listing nor gathers threads. `None` when given up.
#[cfg(any(windows, all(test, not(target_arch = "wasm32"))))]
fn bounded<T: Send + 'static>(key: &str, wait: std::time::Duration, ask: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    use std::sync::{Mutex, PoisonError};
    static OUT: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let out = || OUT.lock().unwrap_or_else(PoisonError::into_inner);
    if out().iter().any(|k| k == key) {
        return None;
    }
    out().push(key.to_string());
    let (tx, rx) = std::sync::mpsc::channel();
    let k = key.to_string();
    let spawned = std::thread::Builder::new().name("printer-driver".into()).spawn(move || {
        let _ = tx.send(ask());
        out().retain(|o| *o != k);
    });
    if spawned.is_err() {
        out().retain(|o| o != key);
        return None;
    }
    rx.recv_timeout(wait).ok()
}

/// The system printers as devices (none when the system has no spooler). Asks the spooler, and
/// on Windows each driver, so it is slow: call it off the UI thread.
#[cfg(all(any(unix, windows), not(target_arch = "wasm32")))]
pub fn printers() -> Vec<PlotterConfig> {
    #[cfg(unix)]
    {
        let queues: Vec<craft_print::Printer> = craft_print::printer_queues().into_iter().take(MAX_PRINTERS).collect();
        list_cups_printers(
            &queues,
            DRIVER_WAIT,
            MAX_CUPS_PROBES,
            CupsDiscover { local: local_ppd, catalog: craft_print::cups::media_catalog, margin: craft_print::cups::paper_margins },
        )
    }
    #[cfg(windows)]
    {
        craft_print::printer_queues().iter().take(MAX_PRINTERS).filter_map(device).collect()
    }
}

/// The craft-print job for a plot sent to `printer` on its paper called `paper`.
#[cfg(all(any(unix, windows), not(target_arch = "wasm32")))]
fn job(printer: &str, paper: &str, copies: u32, title: &str) -> Result<craft_print::Job, String> {
    let job = craft_print::Job {
        printer: Some(printer.to_string()),
        copies: copies.clamp(1, MAX_COPIES),
        title: title.chars().filter(|c| !c.is_control()).take(100).collect(),
        // The plot is already at its scale.
        scaling: craft_print::Scaling::Exact,
        ..craft_print::Job::default()
    };
    // Only CUPS takes the paper as a job option; Windows prints on the driver's paper. A `cfg(unix)`
    // shadow keeps `job` immutable where nothing changes it (`unused_mut` on Windows).
    #[cfg(unix)]
    let job = {
        // The PPD's keyword for the paper: a printer that no longer offers it refuses the plot
        // rather than printing it on its default paper.
        let ppd = queue_papers_for_job(printer, local_ppd, craft_print::cups::media_catalog)
            .filter(|p| !p.papers.is_empty())
            .ok_or_else(|| format!("`{printer}` has no available papers in its PPD or media catalog"))?;
        let keyword = ppd_keyword(&ppd, paper).ok_or_else(|| format!("`{printer}` no longer offers the paper `{paper}`"))?;
        let mut job = job;
        job.options.push(("media".into(), keyword.into()));
        job
    };
    #[cfg(windows)]
    let _ = paper;
    Ok(job)
}

/// Send `pdf` to `printer` on the paper called `paper` (a name [`printers`] gave). Returns the
/// spooler's job id.
#[cfg(all(any(unix, windows), not(target_arch = "wasm32")))]
pub fn print(printer: &str, paper: &str, copies: u32, title: &str, pdf: &[u8]) -> Result<String, String> {
    let said = craft_print::submit(pdf, &job(printer, paper, copies, title)?).map_err(|e| e.to_string())?;
    Ok(job_id(printer, &said))
}

/// The job id in what the spooler said on taking a job for `printer`: CUPS names it
/// `<printer>-<number>`, in a sentence in the user's language (`request id is Office-12 (0
/// file(s))`, `L'id richiesto è Office-12 (0 file/i).`). Without one, the whole reply.
pub fn job_id(printer: &str, said: &str) -> String {
    let id = said.split_whitespace().map(|w| w.trim_end_matches(['.', ',', ';', ')'])).find(|w| {
        w.strip_prefix(printer).and_then(|rest| rest.strip_prefix('-')).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    id.map_or_else(|| said.trim().to_string(), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PPD: &str = r#"*PPD-Adobe: "4.3"
*NickName: "HP DesignJet T120"
*OpenUI *PageSize/Media Size: PickOne
*DefaultPageSize: A4
*PageSize A4/A4: "<</PageSize[595 842]>>setpagedevice"
*PageSize Letter.Fullbleed/US Letter (Borderless): "<</PageSize[612 792]>>setpagedevice"
*PageSize Roll24/Roll 24 in: "<</PageSize[1728 2592]>>setpagedevice"
*PageSize NoSize/No dimension: ""
*CloseUI: *PageSize
*ImageableArea A4/A4: "14.17 14.17 580.83 827.83"
*PaperDimension A4/A4: "595 842"
*PaperDimension Letter.Fullbleed/US Letter (Borderless): "612 792"
*PaperDimension Roll24/Roll 24 in: "1728 2592"
"#;

    #[test]
    fn saved_page_sizes_win_over_extra_dimensions_in_page_order() {
        let ppd = parse_ppd(
            "*DefaultPageSize: A4\n*PageSize A4/Saved sheet: \n*PageSize B5/Small: \n\
            *PaperDimension Roll/Saved sheet: 612 900\n*PaperDimension B5: 499 709\n*PaperDimension A4: 595 842",
        );
        let dev = printer_config("Local", "", &ppd);
        assert_eq!(ppd_keyword(&ppd, &dev.default_paper), Some("A4"));
        assert_eq!(dev.papers[0].name, "Saved sheet");
        assert!(dev.papers[0].width < 612. / PT_PER_MM);
    }

    #[test]
    fn saved_default_beyond_the_shared_catalog_limit_survives() {
        let mut text = String::from("*DefaultPageSize: Last\n");
        for i in 1..cadcraft_doc::MAX_DEVICE_PAPERS {
            text.push_str(&format!("*PageSize P{i}: \n*PaperDimension P{i}: {} 842\n", 400 + i));
        }
        text.push_str("*PageSize Last/Saved roll: \n*PaperDimension Last: 612 900");
        let ppd = parse_ppd(&text);
        let dev = printer_config("Local", "", &ppd);
        assert_eq!(dev.default_paper, "Saved roll");
        assert_eq!(ppd_keyword(&ppd, &dev.default_paper), Some("Last"));
    }

    #[cfg(unix)]
    #[test]
    fn catalogs_precede_margins_even_with_more_queues_than_workers() {
        use std::sync::{Arc, Mutex};
        let calls = Arc::new(Mutex::new(Vec::new()));
        let log = calls.clone();
        let margins = calls.clone();
        let queues = ["FirstCatalog".into(), "SecondCatalog".into()];
        let results = probe_driverless_queues(
            &queues,
            std::time::Duration::from_secs(5),
            1,
            move |name| {
                log.lock().unwrap().push(name.to_string());
                craft_print::cups::parse_ppd_media("*PaperDimension A4: 595 842")
            },
            move |_, _, _, _| {
                margins.lock().unwrap().push("margin".into());
                None
            },
        );
        assert!(queues.iter().all(|q| results[q].papers.len() == 1));
        assert_eq!(&calls.lock().unwrap()[..2], &queues);

        // Queues not asked yet come before the ones that took the time.
        {
            use std::sync::mpsc;
            use std::time::{Duration, Instant};
            let queues = ["RotateA".to_string(), "RotateB".to_string(), "RotateC".to_string()];
            let mut first_asked = Vec::new();
            for _ in 0..queues.len() {
                let (release, gate) = mpsc::channel::<()>();
                let gate = Mutex::new(gate);
                let asked = Arc::new(Mutex::new(Vec::new()));
                let log = Arc::clone(&asked);
                // One worker, held in the first queue's catalog, which answers nothing.
                probe_driverless_queues(
                    &queues,
                    Duration::from_millis(300),
                    1,
                    move |name| {
                        log.lock().unwrap().push(name.to_string());
                        let _ = gate.lock().unwrap().recv();
                        craft_print::cups::MediaCatalog::default()
                    },
                    |_, _, _, _| None,
                );
                let name = asked.lock().unwrap().first().cloned().expect("a queue was asked");
                release.send(()).unwrap();
                let start = Instant::now();
                while CupsInFlight::claim(&name).is_none() {
                    assert!(start.elapsed() < Duration::from_secs(5), "{name} never ended");
                    std::thread::sleep(Duration::from_millis(5));
                }
                first_asked.push(name);
            }
            first_asked.sort();
            assert_eq!(first_asked, queues, "each listing asked another queue first");
        }
    }

    #[cfg(unix)]
    #[test]
    fn refresh_keeps_printable_areas_only_for_unchanged_sheets() {
        use std::sync::{Arc, Mutex};
        let name = "RefreshMargins";
        let queues = [name.to_string()];
        let first = probe_driverless_queues(
            &queues,
            std::time::Duration::from_secs(5),
            1,
            |_| craft_print::cups::parse_ppd_media("*PaperDimension A: 600 800\n*PaperDimension B: 600 800\n*PaperDimension C: 600 800"),
            |_, _, _, _| Some([10., 20., 30., 40.]),
        );
        let area = first[name].papers[0].imageable.unwrap();
        // A newer catalog: A reordered and relabelled, B and C resized on different axes, and a
        // same-size D added.
        let media = "*PaperDimension D: 600 800\n*PaperDimension A/New label: 600 800\n*PaperDimension B: 610 800\n*PaperDimension C: 600 810";
        CachedCatalog::save(name, catalog_papers(craft_print::cups::parse_ppd_media(media)));
        let next = CachedCatalog::get(name).unwrap();
        assert_eq!(next.papers.iter().filter(|p| p.imageable.is_some()).count(), 1);
        assert!(next.papers.iter().any(|p| p.keyword == "A" && p.imageable == Some(area)));
        // A listing asks for the sheets without an area only.
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        let found = probe_driverless_queues(
            &queues,
            std::time::Duration::from_secs(5),
            1,
            |_| panic!("a kept catalog is not asked again"),
            move |_, key, _, _| {
                log.lock().unwrap().push(key.to_string());
                Some([1.; 4])
            },
        );
        assert_eq!(*asked.lock().unwrap(), ["D", "B", "C"]);
        assert!(found[name].papers.iter().all(|p| p.imageable.is_some()));
        assert!(found[name].papers.iter().any(|p| p.keyword == "A" && p.imageable == Some(area)));

        // A sheet the printer gave no printable area for is not asked again, so the sheets after it get their turn.
        {
            let name = "SilentSheet";
            let queues = [name.to_string()];
            let asked = Arc::new(Mutex::new(Vec::new()));
            let list = || {
                let log = Arc::clone(&asked);
                probe_driverless_queues(
                    &queues,
                    std::time::Duration::from_secs(5),
                    1,
                    |_| craft_print::cups::parse_ppd_media("*PaperDimension A: 600 800\n*PaperDimension B: 600 900"),
                    move |_, key, _, _| {
                        log.lock().unwrap().push(key.to_string());
                        (key == "B").then_some([1.; 4])
                    },
                )
            };
            let first = list();
            assert_eq!(first[name].papers.iter().map(|p| p.imageable.is_some()).collect::<Vec<_>>(), [false, true]);
            let second = list();
            assert_eq!(*asked.lock().unwrap(), ["A", "B"], "the second listing asks for nothing again");
            assert_eq!(second[name].papers[0].imageable, None);
        }
    }

    #[cfg(unix)]
    #[test]
    fn late_catalog_and_pending_margins_keep_sheets_for_refresh_and_job() {
        use std::sync::{Mutex, mpsc};
        use std::time::{Duration, Instant};
        let queues = ["LateCatalog".to_string(), "BusyMargin".to_string()];
        let (send, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let (finish, stalled) = mpsc::channel();
        let stalled = Mutex::new(stalled);
        let first = probe_driverless_queues(
            &queues,
            Duration::from_millis(250),
            2,
            move |name| {
                if name == "LateCatalog" {
                    let _ = wait.lock().unwrap().recv();
                }
                craft_print::cups::parse_ppd_media("*PaperDimension A4: 595 842")
            },
            move |_, _, _, _| {
                let _ = stalled.lock().unwrap().recv();
                None
            },
        );
        assert_eq!(first["BusyMargin"].papers.len(), 1);
        send.send(()).unwrap();
        let start = Instant::now();
        // The slow margin must not hold the completed catalog's claim.
        while CupsInFlight::claim("LateCatalog").is_none() {
            assert!(start.elapsed() < Duration::from_secs(5), "catalog still claimed while a different queue waits on margins");
            std::thread::sleep(Duration::from_millis(5));
        }
        let next = probe_driverless_queues(&queues, Duration::from_secs(5), 2, |_| Default::default(), |_, _, _, _| None);
        finish.send(()).unwrap();
        for name in &queues {
            assert_eq!(next.get(name).and_then(|p| ppd_keyword(p, "A4")), Some("A4"), "{name}");
            let job = queue_papers_for_job(name, |_| None, |_| panic!("fresh catalog queried again")).unwrap();
            assert_eq!(ppd_keyword(&job, "A4"), Some("A4"));
        }

        // A catalog that came after the listing gets its printable areas at the next listing, without being asked again.
        {
            let name = "SlowCatalogMargins";
            let queues = [name.to_string()];
            let (release, gate) = mpsc::channel::<()>();
            let gate = Mutex::new(gate);
            let first = probe_driverless_queues(
                &queues,
                Duration::from_millis(100),
                1,
                move |_| {
                    let _ = gate.lock().unwrap().recv();
                    craft_print::cups::parse_ppd_media("*PaperDimension A4: 595 842")
                },
                |_, _, _, _| Some([1.; 4]),
            );
            assert!(!first.contains_key(name), "the catalog answers after the listing");
            release.send(()).unwrap();
            let start = Instant::now();
            while CupsInFlight::claim(name).is_none() {
                assert!(start.elapsed() < Duration::from_secs(5), "the late catalog never ended");
                std::thread::sleep(Duration::from_millis(5));
            }
            let next = probe_driverless_queues(
                &queues,
                Duration::from_secs(5),
                1,
                |_| panic!("a kept catalog is not asked again"),
                |_, _, _, _| Some([1.; 4]),
            );
            assert!(next[name].papers.iter().all(|p| p.imageable.is_some()), "{:?}", next[name]);
        }
    }

    #[test]
    fn dimension_only_media_and_saved_page_labels_survive() {
        let ppd = parse_ppd("*PageSize A4/Saved sheet: \n*PaperDimension A4/Other: 595 842\n*PaperDimension Roll/Roll stock: 612 900");
        assert_eq!(ppd_keyword(&ppd, "Saved sheet"), Some("A4"));
        assert_eq!(ppd_keyword(&ppd, "Roll stock"), Some("Roll"));
    }

    #[test]
    fn ppd_tabs_and_case_insensitive_keywords_keep_labels_and_margins() {
        let text = "*NickName: \"Tab Printer\"\n\
            *DefaultPageSize: A4\n\
            *PageSize\ta4/Saved A4: \"\"\n\
            *PaperDimension\ta4: \"595 842\"\n\
            *ImageableArea\tA4: \"14.17 14.17 580.83 827.83\"\n";
        let ppd = parse_ppd(text);
        assert_eq!(ppd.nick_name, "Tab Printer");
        assert_eq!(ppd.papers.len(), 1);
        assert_eq!(ppd.papers[0].name, "Saved A4");
        assert_eq!(ppd.papers[0].imageable, Some([14.17, 14.17, 580.83, 827.83]));
        let dev = printer_config("TabQueue", "", &ppd);
        assert_eq!(dev.default_paper, "Saved A4");
        let a4 = dev.paper("Saved A4").unwrap();
        assert!(a4.margins.is_some_and(|m| m.iter().all(|m| (m - 5.0).abs() < 0.05)), "{:?}", a4.margins);
    }

    #[cfg(unix)]
    #[test]
    fn a_queue_without_a_ppd_or_known_sheets_is_still_listed() {
        let queue =
            craft_print::Printer { name: "cadcraft-test-no-such-queue".into(), description: "Driverless".into(), default: false, two_sided: None };
        let listed = device(&queue).unwrap();
        assert_eq!(listed.description, queue.description);
        assert!(listed.papers.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn cups_local_ppd_skips_catalog_and_driverless_queues_share_one_budget() {
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        };
        use std::time::Duration;

        let sample_catalog = || craft_print::cups::MediaCatalog {
            sizes: vec![craft_print::cups::MediaSize { key: "A4".into(), label: "A4".into(), width: 595.0, height: 842.0 }],
            default: Some("A4".into()),
            custom_ranges: Vec::new(),
        };

        let local_catalog_calls = Arc::new(AtomicUsize::new(0));
        let asleep1_calls = Arc::new(AtomicUsize::new(0));
        let (release_margin_tx, release_margin_rx) = mpsc::channel::<()>();
        let release_margin_rx = Arc::new(Mutex::new(release_margin_rx));
        let (tx3, rx3) = mpsc::channel::<()>();
        let (tx4, rx4) = mpsc::channel::<()>();
        let rx3 = Arc::new(Mutex::new(rx3));
        let rx4 = Arc::new(Mutex::new(rx4));

        let queues = vec![
            craft_print::Printer { name: "LocalPpd".into(), description: "Local".into(), default: false, two_sided: None },
            craft_print::Printer { name: "DriverlessAwake".into(), description: "Awake".into(), default: false, two_sided: None },
            craft_print::Printer { name: "DriverlessSlowMargin".into(), description: "SlowM".into(), default: false, two_sided: None },
            craft_print::Printer { name: "DriverlessAsleep1".into(), description: "Sleep1".into(), default: false, two_sided: None },
            craft_print::Printer { name: "DriverlessAsleep2".into(), description: "Sleep2".into(), default: false, two_sided: None },
        ];

        let catalog_calls = Arc::clone(&local_catalog_calls);
        let asleep1_count = Arc::clone(&asleep1_calls);
        let budget = Duration::from_millis(150);
        let listed = list_cups_printers(
            &queues,
            budget,
            4,
            CupsDiscover {
                local: |name: &str| (name == "LocalPpd").then(|| parse_ppd(PPD)),
                catalog: move |name: &str| match name {
                    "LocalPpd" => {
                        catalog_calls.fetch_add(1, Ordering::Relaxed);
                        sample_catalog()
                    }
                    "DriverlessAwake" | "DriverlessSlowMargin" => sample_catalog(),
                    "DriverlessAsleep1" => {
                        asleep1_count.fetch_add(1, Ordering::Relaxed);
                        let _ = rx3.lock().unwrap().recv();
                        sample_catalog()
                    }
                    "DriverlessAsleep2" => {
                        let _ = rx4.lock().unwrap().recv();
                        sample_catalog()
                    }
                    _ => craft_print::cups::MediaCatalog::default(),
                },
                margin: move |name: &str, _key: &str, _w: f64, _h: f64| match name {
                    "DriverlessAwake" => Some([14.17; 4]),
                    "DriverlessSlowMargin" => {
                        let _ = release_margin_rx.lock().unwrap().recv();
                        Some([14.17; 4])
                    }
                    _ => None,
                },
            },
        );

        assert_eq!(local_catalog_calls.load(Ordering::Relaxed), 0, "local PPD queue must not call media_catalog");
        assert_eq!(listed.len(), 5);
        assert!(listed[0].paper("A4").is_some(), "local PPD queue listed with papers");
        let awake_a4 = listed[1].paper("A4").unwrap();
        assert!(awake_a4.margins.is_some_and(|m| m.iter().all(|m| (m - 5.0).abs() < 0.05)), "awake margins: {:?}", awake_a4.margins);
        let slow_margin_a4 = listed[2].paper("A4").unwrap();
        assert_eq!(slow_margin_a4.margins, None, "slow margin keeps catalog paper unmeasured");
        assert!(listed[3].papers.is_empty() && listed[4].papers.is_empty(), "sleeping queues timed out without blocking");

        // A second listing while DriverlessAsleep1 is still stuck does not spawn a duplicate probe.
        let asleep1_again = Arc::clone(&asleep1_calls);
        let second = list_cups_printers(
            &queues[3..4],
            Duration::from_secs(2),
            4,
            CupsDiscover {
                local: |_: &str| None,
                catalog: move |_: &str| {
                    asleep1_again.fetch_add(1, Ordering::Relaxed);
                    sample_catalog()
                },
                margin: |_: &str, _: &str, _: f64, _: f64| None,
            },
        );
        assert_eq!(second.len(), 1);
        assert_eq!(asleep1_calls.load(Ordering::Relaxed), 1, "stuck queue is skipped while its probe is still out");

        // While DriverlessAsleep1 is still stuck in listing discovery, job lookup for it is not refused.
        let job_ppd = queue_papers_for_job("DriverlessAsleep1", |_| None, |_| sample_catalog()).unwrap();
        assert_eq!(ppd_keyword(&job_ppd, "A4"), Some("A4"));

        // Release blocked background threads so they clean up their in-flight entries.
        let _ = release_margin_tx.send(());
        let _ = tx3.send(());
        let _ = tx4.send(());
    }

    #[test]
    fn a_paper_with_a_long_name_is_listed_and_printed_by_the_same_name() {
        let long = "Custom roll ".repeat(12);
        let text = format!(
            "*PageSize Long/{long}: \"\"\n*PageSize Long.Fullbleed/{long} (Borderless): \"\"\n\
             *PaperDimension Long/{long}: \"612 792\"\n*PaperDimension Long.Fullbleed/{long}: \"612 792\"\n"
        );
        let ppd = parse_ppd(&text);
        let dev = printer_config("Roll", "", &ppd);
        let keywords: Vec<Option<&str>> = dev.papers.iter().map(|p| ppd_keyword(&ppd, &p.name)).collect();
        assert_eq!(keywords, [Some("Long"), Some("Long.Fullbleed")], "{:?}", dev.papers);
    }

    #[test]
    fn a_landscape_windows_default_keeps_its_printable_area() {
        // A landscape sheet with a different margin on each side.
        let (w, h) = (841.89, 595.276);
        let (l, t, r, b) = (10.0, 20.0, 30.0, 40.0);
        let dev = windows_config("Wide", (w, h), (l, t, w - l - r, h - t - b));
        let p = dev.paper(&dev.default_paper).unwrap();
        assert!(p.width < p.height, "stored portrait: {p:?}");
        // Turned back to the sheet the driver gave, the margins are where the driver put them.
        let [ml, mb, mr, mt] = p.margins.unwrap();
        let turned = [mt, ml, mb, mr];
        let given = [l, b, r, t].map(|v| v / PT_PER_MM);
        assert!(turned.iter().zip(given).all(|(a, g)| (a - g).abs() < 0.01), "{turned:?} vs {given:?}");
    }

    #[test]
    fn a_stuck_driver_is_given_up_and_not_asked_again_while_stuck() {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let quick = std::time::Duration::from_millis(50);
        assert_eq!(bounded("Asleep", quick, move || wait.recv().is_ok()), None);
        // Still stuck: not asked again (this one would answer).
        assert_eq!(bounded("Asleep", std::time::Duration::from_secs(5), || true), None);
        assert_eq!(bounded("Awake", std::time::Duration::from_secs(5), || 7), Some(7));
        release.send(()).unwrap();
        let start = std::time::Instant::now();
        while bounded("Asleep", std::time::Duration::from_secs(5), || true).is_none() {
            assert!(start.elapsed() < std::time::Duration::from_secs(5), "asked again once its driver answered");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn a_ppd_gives_the_papers_with_their_printable_areas() {
        let ppd = parse_ppd(PPD);
        assert_eq!(ppd.nick_name, "HP DesignJet T120");
        assert_eq!(ppd.default_size, "A4");
        let names: Vec<&str> = ppd.papers.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["A4", "US Letter (borderless)", "Roll 24 in"]);
        assert_eq!(ppd_keyword(&ppd, "roll 24 IN"), Some("Roll24"));
        assert_eq!(ppd_keyword(&ppd, "A3"), None);

        let dev = printer_config("Office_T120", "", &ppd);
        assert!(dev.system);
        assert_eq!(dev.output, PlotOutput::Pdf);
        assert_eq!(dev.description, "HP DesignJet T120");
        // The PPD's default, under the PPD's name for it.
        assert_eq!(dev.default_paper, "A4");
        let a4 = dev.paper("A4").unwrap();
        assert!((a4.width - 209.9).abs() < 0.1 && (a4.height - 297.0).abs() < 0.1, "{a4:?}");
        assert!(a4.margins.is_some_and(|m| m.iter().all(|m| (m - 5.0).abs() < 0.05)), "{:?}", a4.margins);
        assert_eq!(dev.paper("US Letter (borderless)").unwrap().margins, Some([0.0; 4]), "a PPD paper without a printable area has none");
        // The spooler's own name for the printer wins over the PPD's.
        assert_eq!(printer_config("Office_T120", "Plotter, 2nd floor", &ppd).description, "Plotter, 2nd floor");
    }

    #[test]
    fn a_windows_printer_starts_from_its_default_paper() {
        // A4 with a 1/4 in printable margin left and right, 1/6 in top and bottom.
        let dev = windows_config("Kyocera", (595.276, 841.89), (18.0, 12.0, 559.276, 817.89));
        assert!(dev.system);
        // Named like the standard size it is.
        let a4_name = cadcraft_render::paper_size("A4").unwrap().name;
        assert_eq!(dev.default_paper, a4_name);
        let a4 = dev.paper(a4_name).unwrap();
        let [l, b, r, t] = a4.margins.unwrap();
        assert!((l - 6.35).abs() < 0.01 && (r - 6.35).abs() < 0.01, "{:?}", a4.margins);
        assert!((t - 4.233).abs() < 0.01 && (b - 4.233).abs() < 0.01, "{:?}", a4.margins);
        assert_eq!(dev.papers.iter().filter(|p| p.name == a4_name).count(), 1, "the standard A4 is not listed twice");
        assert!(dev.paper(cadcraft_render::paper_size("A3").unwrap().name).is_some(), "the standard sizes follow");
        // A size that is no standard one is still the default, under a name of its own.
        let odd = windows_config("Label", (288.0, 432.0), (0.0, 0.0, 288.0, 432.0));
        let label = odd.paper(&odd.default_paper).unwrap();
        assert!(cadcraft_render::paper_size(&label.name).is_none(), "{}", label.name);
        assert!((label.width - 101.6).abs() < 0.1 && (label.height - 152.4).abs() < 0.1, "{label:?}");
        assert_eq!(label.margins, Some([0.0; 4]));
    }

    #[test]
    fn the_job_id_is_found_in_any_language() {
        let p = "Brother_MFC_L2750DW_series";
        for said in
            ["request id is Brother_MFC_L2750DW_series-18 (0 file(s))", "L\u{2019}id richiesto \u{e8} Brother_MFC_L2750DW_series-18 (0 file/i)."]
        {
            assert_eq!(job_id(p, said), "Brother_MFC_L2750DW_series-18", "{said}");
        }
        // Another printer's job, or no id at all: the reply as it is.
        assert_eq!(job_id("Office", "request id is Office_2-4"), "request id is Office_2-4");
        assert_eq!(job_id(p, " 42 \n"), "42");
    }

    #[cfg(unix)]
    #[test]
    fn a_job_is_sent_unscaled_and_a_paper_the_printer_lacks_is_refused() {
        // No PPD for this queue on any test machine: the plot is refused, never sent on the
        // printer's default paper.
        let err = job("cadcraft-test-no-such-queue", "A4", 2, "Drawing - Model").unwrap_err();
        assert!(err.contains("PPD"), "{err}");
    }

    #[cfg(windows)]
    #[test]
    fn a_job_is_sent_unscaled() {
        let j = job("Kyocera", "A4", 1000, "Drawing\n- Model").unwrap();
        assert_eq!(j.scaling, craft_print::Scaling::Exact);
        assert_eq!(j.copies, MAX_COPIES);
        assert_eq!(j.title, "Drawing- Model");
    }
}
