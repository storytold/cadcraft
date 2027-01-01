//! System printers as plot devices, through the shared `craft-print` spooler (storytold/craft-libs#4859).
//!
//! `craft-print` lists the printers and submits the job; this module only turns each printer into
//! a [`PlotterConfig`] with its papers and printable areas, and names the paper of a job:
//!
//! - **CUPS (macOS, Linux):** the papers of the queue's PPD (`*PaperDimension`, `*ImageableArea`),
//!   and the job names its paper with the PPD's own keyword as the `media` option, as PdfCraft
//!   does. A queue without a PPD offers no papers of its own and is left out.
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
    /// Printable area: lower-left x, y and upper-right x, y (points).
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

/// A PPD main keyword line: `*Key Option/Label: Value` → (key, option, label, value).
fn ppd_line(line: &str) -> Option<(&str, &str, &str, &str)> {
    let rest = line.strip_prefix('*')?;
    let (head, value) = rest.split_once(':')?;
    let (key, option) = head.split_once(' ').unwrap_or((head, ""));
    let (option, label) = option.split_once('/').unwrap_or((option, ""));
    Some((key.trim(), option.trim(), label.trim(), value.trim().trim_matches('"').trim()))
}

fn numbers<const N: usize>(s: &str) -> Option<[f64; N]> {
    let v: Vec<f64> = s.split_whitespace().filter_map(|t| t.parse().ok()).filter(|x: &f64| x.is_finite()).collect();
    v.try_into().ok()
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

/// Parse a PPD's nickname, default page size and page sizes (with `PaperDimension` and
/// `ImageableArea`). Page sizes without dimensions are dropped.
pub fn parse_ppd(text: &str) -> Ppd {
    let mut ppd = Ppd::default();
    let mut sizes: Vec<(String, String)> = Vec::new();
    let mut dims: Vec<(String, [f64; 2])> = Vec::new();
    let mut areas: Vec<(String, [f64; 4])> = Vec::new();
    for line in text.lines() {
        let Some((key, option, label, value)) = ppd_line(line) else { continue };
        match key {
            "NickName" => ppd.nick_name = value.to_string(),
            "DefaultPageSize" => ppd.default_size = value.to_string(),
            "PageSize" if !option.is_empty() && !sizes.iter().any(|(k, _)| k == option) => sizes.push((option.into(), label.into())),
            "PaperDimension" => {
                if let Some(d) = numbers::<2>(value) {
                    dims.push((option.into(), d));
                }
            }
            "ImageableArea" => {
                if let Some(a) = numbers::<4>(value) {
                    areas.push((option.into(), a));
                }
            }
            _ => {}
        }
    }
    for (keyword, label) in sizes {
        let Some((_, [w, h])) = dims.iter().find(|(k, _)| *k == keyword) else { continue };
        if *w <= 0.0 || *h <= 0.0 {
            continue;
        }
        let imageable = areas.iter().find(|(k, _)| *k == keyword).map(|(_, a)| *a);
        ppd.papers.push(PpdPaper { name: paper_name(&keyword, &label), keyword, width: *w, height: *h, imageable });
    }
    ppd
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
        system_default: false,
    }
    .sanitized()
}

/// The device a CUPS queue becomes, with the PPD's papers. `description` is the spooler's name
/// for the printer; empty, the PPD's nickname.
pub fn printer_config(name: &str, description: &str, ppd: &Ppd) -> PlotterConfig {
    let papers: Vec<DevicePaper> = ppd
        .papers
        .iter()
        .map(|p| {
            let margins = p.imageable.map_or([0.0; 4], |[llx, lly, urx, ury]| {
                [llx / PT_PER_MM, lly / PT_PER_MM, (p.width - urx) / PT_PER_MM, (p.height - ury) / PT_PER_MM]
            });
            DevicePaper { name: p.name.clone(), width: p.width / PT_PER_MM, height: p.height / PT_PER_MM, margins }
        })
        .collect();
    let default_paper = ppd.papers.iter().find(|p| p.keyword == ppd.default_size).map(|p| p.name.clone()).unwrap_or_default();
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
    let mut papers = vec![DevicePaper { name: default_name.clone(), width: w, height: h, margins }];
    papers.extend(cadcraft_render::PAPER_SIZES.iter().filter(|s| !same(s)).map(|s| DevicePaper {
        name: s.name.into(),
        width: s.width_mm,
        height: s.height_mm,
        margins: s.margins_mm(),
    }));
    system_device(name, "", default_name, papers)
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
fn ppd(queue: &str) -> Option<Ppd> {
    // A queue name, never a path: an instance (`queue/instance`) shares its queue's PPD.
    let queue = queue.split('/').next()?;
    if queue.is_empty() || queue.starts_with('.') || queue.contains(['\\', '\0']) {
        return None;
    }
    let path = std::path::Path::new("/etc/cups/ppd").join(format!("{queue}.ppd"));
    if std::fs::metadata(&path).ok()?.len() > MAX_PPD {
        return None;
    }
    Some(parse_ppd(&craft_print::ppd_text(&std::fs::read(path).ok()?)))
}

/// The device for one printer craft-print listed; `None` when it offers no papers.
#[cfg(all(any(unix, windows), not(target_arch = "wasm32")))]
fn device(p: &craft_print::Printer) -> Option<PlotterConfig> {
    #[cfg(unix)]
    {
        ppd(&p.name).filter(|ppd| !ppd.papers.is_empty()).map(|ppd| printer_config(&p.name, &p.description, &ppd))
    }
    #[cfg(windows)]
    {
        // A driver can take as long as it likes (a network printer asleep): it gets a while.
        let name = p.name.clone();
        let page = bounded(&p.name, DRIVER_WAIT, move || craft_print::rgb::page(&name, None).ok())??;
        Some(windows_config(&p.name, page.paper, page.printable))
    }
}

/// Longest a printer's driver is waited for when the printers are listed.
#[cfg(windows)]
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
    let queues = craft_print::printer_queues();
    queues.iter().take(MAX_PRINTERS).filter_map(|p| Some(PlotterConfig { system_default: p.default, ..device(p)? })).collect()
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
        let ppd = ppd(printer).ok_or_else(|| format!("`{printer}` has no printer description (PPD) to take the paper from"))?;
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
        let [ml, mb, mr, mt] = p.margins;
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
        assert!(a4.margins.iter().all(|m| (m - 5.0).abs() < 0.05), "{:?}", a4.margins);
        assert_eq!(dev.paper("US Letter (borderless)").unwrap().margins, [0.0; 4]);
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
        let [l, b, r, t] = a4.margins;
        assert!((l - 6.35).abs() < 0.01 && (r - 6.35).abs() < 0.01, "{:?}", a4.margins);
        assert!((t - 4.233).abs() < 0.01 && (b - 4.233).abs() < 0.01, "{:?}", a4.margins);
        assert_eq!(dev.papers.iter().filter(|p| p.name == a4_name).count(), 1, "the standard A4 is not listed twice");
        assert!(dev.paper(cadcraft_render::paper_size("A3").unwrap().name).is_some(), "the standard sizes follow");
        // A size that is no standard one is still the default, under a name of its own.
        let odd = windows_config("Label", (288.0, 432.0), (0.0, 0.0, 288.0, 432.0));
        let label = odd.paper(&odd.default_paper).unwrap();
        assert!(cadcraft_render::paper_size(&label.name).is_none(), "{}", label.name);
        assert!((label.width - 101.6).abs() < 0.1 && (label.height - 152.4).abs() < 0.1, "{label:?}");
        assert_eq!(label.margins, [0.0; 4]);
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
