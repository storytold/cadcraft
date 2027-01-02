//! #3433: -PLOT and -PAGESETUP typed at the command line, in a script or from `(command …)` ask
//! for their options one at a time and run the `plot` and `pagesetup` commands with the answers,
//! so a script or a LISP routine can set a layout's paper and plot it without a dialog.
//!
//! In its own test binary, not `tests/it`, because it installs the real plotter: the io hooks
//! are process-wide and set once (`set_io` keeps the first value), so in `tests/it` they would
//! change what the other tests' saves and plots do, by test order.

use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::cmd::plotters::{PlotterStore, set_plotter_store};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

#[path = "support/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

/// ISO A4 in points, short side first.
const A4_PT: (f64, f64) = (595.28, 841.89);
/// ISO A3 in points, short side first.
const A3_PT: (f64, f64) = (841.89, 1190.55);

/// A session with the real plotter, the built-in devices only, and one line in model space.
fn session() -> Session {
    set_plotter_store(PlotterStore::memory());
    set_io(IoHooks {
        read: |_, _| Err("no reader in this test".into()),
        write: |_, _| Err("no writer in this test".into()),
        plot: Some(|d, space, opts| cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())),
    });
    let mut s = Session::new();
    s.cmdline("line 0,0 100,50").unwrap();
    s.cmdline("").unwrap();
    s
}

/// A path in `dir` written with forward slashes, so it reads the same in a script line and in a
/// LISP string.
fn out(dir: &TempDir, name: &str) -> String {
    dir.path_str(name).replace('\\', "/")
}

/// The page size of a plotted PDF in points, as (width, height).
fn media(path: &str) -> (f64, f64) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    assert!(bytes.starts_with(b"%PDF"), "{path} is a PDF");
    let text = String::from_utf8_lossy(&bytes);
    let at = text.find("/MediaBox").expect("the PDF names its page size");
    let rest = &text[at..];
    let (open, close) = (rest.find('[').expect("["), rest.find(']').expect("]"));
    let n: Vec<f64> = rest[open + 1..close].split_whitespace().filter_map(|t| t.parse().ok()).collect();
    assert_eq!(n.len(), 4, "a page box has four numbers: {n:?}");
    (n[2] - n[0], n[3] - n[1])
}

/// Whether a page is the sheet `size` (short side first), turned to landscape or not.
fn is_sheet(page: (f64, f64), size: (f64, f64), landscape: bool) -> bool {
    let want = if landscape { (size.1, size.0) } else { size };
    (page.0 - want.0).abs() < 0.5 && (page.1 - want.1).abs() < 0.5
}

/// The stored page setup of a layout, as the `pagesetup` query reports it.
fn page(s: &mut Session, layout: &str) -> Value {
    s.execute("pagesetup", &json!({ "layout": layout })).unwrap()["page"].clone()
}

/// The question on the command line now, as shown.
fn asked(s: &Session) -> String {
    s.current_prompt().expect("a question is asked").display()
}

/// A script's long form on the Model tab plots a PDF on the paper and in the orientation its
/// answers name.
#[test]
fn the_long_form_on_model_plots_the_asked_paper_and_orientation() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-model");
    let pdf = out(&dir, "model.pdf");
    s.script(&format!("-PLOT Y\nModel\nCADCraft PDF\nA3\nM L N E F C Y\n.\nY A\n{pdf}\nN Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert!(is_sheet(media(&pdf), A3_PT, true), "{:?}", media(&pdf));

    // The other orientation and another paper, to show the answers decide and not a default.
    let pdf = out(&dir, "model-portrait.pdf");
    s.script(&format!("-PLOT Y\nModel\nCADCraft PDF\nA4\nM P N E F C Y\n.\nY A\n{pdf}\nN Y\n")).unwrap();
    assert!(is_sheet(media(&pdf), A4_PT, false), "{:?}", media(&pdf));
}

/// The long form on a layout asks the layout's own questions (no shade plot; lineweight scaling,
/// paper space first and hiding instead) and plots that layout on the asked paper, without
/// touching its stored page setup when the answer to saving is No.
#[test]
fn the_long_form_on_a_layout_plots_the_asked_paper_and_keeps_the_page_setup() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-layout");
    let pdf = out(&dir, "layout.pdf");
    let before = page(&mut s, "Layout1");
    s.script(&format!("-PLOT Y\nLayout1\nCADCraft PDF\nA4\nM P N L 1=1 0,0 Y\n.\nY N N N\n{pdf}\nN Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert!(is_sheet(media(&pdf), A4_PT, false), "{:?}", media(&pdf));
    assert_eq!(page(&mut s, "Layout1"), before, "saving answered No: the layout keeps its page setup");
}

/// The short form asks the layout, a page setup name, the device and the file, and plots the
/// layout with its stored page setup.
#[test]
fn the_short_form_plots_the_layout_as_its_page_setup_says() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-short");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A3", "landscape": true })).unwrap();
    let pdf = out(&dir, "short.pdf");
    s.cmdline("-PLOT").unwrap();
    let mut seen = vec![asked(&s)];
    for answer in ["N", "Layout1", "", "CADCraft PDF", &pdf, "", ""] {
        s.cmdline(answer).unwrap();
        seen.extend(s.current_prompt().map(|p| p.display()));
    }
    assert_eq!(seen.len(), 7, "seven questions: {seen:#?}");
    let has = |i: usize, word: &str| seen[i].to_lowercase().contains(word);
    assert!(
        has(0, "detailed") && has(1, "layout") && has(2, "page setup") && has(3, "device") && has(4, "file") && has(5, "save") && has(6, "go ahead"),
        "{seen:#?}"
    );
    assert!(s.current_prompt().is_none());
    assert!(is_sheet(media(&pdf), A3_PT, true), "{:?}", media(&pdf));
}

/// An AutoLISP routine plots through `(command "_-PLOT" …)` and sets a layout's page setup
/// through `(command "_-PAGESETUP" …)`, with underscored keywords as routines write them.
#[test]
fn lisp_command_plots_and_sets_a_page_setup() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-lisp");
    let pdf = out(&dir, "lisp.pdf");
    s.script(&format!(r#"(command "_-PLOT" "_Y" "Model" "CADCraft PDF" "A4" "_M" "_P" "_N" "_E" "_F" "_C" "_Y" "." "_Y" "_A" "{pdf}" "_N" "_Y")"#))
        .unwrap();
    assert!(s.current_prompt().is_none(), "the routine answered every question: {:?}", s.current_prompt());
    assert!(is_sheet(media(&pdf), A4_PT, false), "{:?}", media(&pdf));

    s.script(r#"(command "_-PAGESETUP" "Layout1" "CADCraft PDF" "A3" "_M" "_L" "_N" "_L" "_F" "0,0" "_Y" "monochrome.ctb" "_N" "_N" "_N" "_N")"#)
        .unwrap();
    assert!(s.current_prompt().is_none(), "the routine answered every question: {:?}", s.current_prompt());
    let p = page(&mut s, "Layout1");
    assert_eq!(p["device"], "CADCraft PDF");
    assert!(p["paper"].as_str().unwrap().contains("A3"), "{p}");
    assert_eq!(p["landscape"], true);
    assert_eq!(p["paperMm"], true);
    assert_eq!(p["scaleToFit"], true);
    assert_eq!(p["plotStyleTable"], "monochrome.ctb");
    assert_eq!(p["lineweights"], false);
}

/// -PAGESETUP from a script stores the answers on the layout, the `pagesetup` query reads them
/// back, the other layout is untouched, and the whole command is one undo step.
#[test]
fn pagesetup_script_changes_the_stored_page_setup() {
    let mut s = session();
    let before = page(&mut s, "Layout1");
    let other = page(&mut s, "Layout2");
    s.script("-PAGESETUP\nLayout1\nCADCraft PDF\nA3\nM P N L 1=2 0,0 Y\ngrayscale.ctb\nY N N N\n").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    let p = page(&mut s, "Layout1");
    assert_ne!(p, before);
    assert_eq!(p["device"], "CADCraft PDF");
    assert!(p["paper"].as_str().unwrap().contains("A3"), "{p}");
    assert_eq!((&p["landscape"], &p["paperMm"], &p["scaleToFit"]), (&json!(false), &json!(true), &json!(false)));
    assert!((p["scale"].as_f64().unwrap() - 0.5).abs() < 1e-9, "1=2 is half a paper unit per drawing unit: {p}");
    assert_eq!(p["plotStyleTable"], "grayscale.ctb");
    assert_eq!(page(&mut s, "Layout2"), other);
    s.undo().unwrap();
    assert_eq!(page(&mut s, "Layout1"), before, "one undo step takes the page setup back");
}

/// Enter at every question takes the default the question shows: on the Model tab the long form
/// asks its seventeen questions in order and plots as the `plot` command does with those
/// defaults; on a layout the defaults are its stored page setup.
#[test]
fn enter_takes_the_shown_default_at_each_question() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-enter");
    let pdf = out(&dir, "enter.pdf");
    s.cmdline("-PLOT").unwrap();
    s.cmdline("Y").unwrap();
    let mut seen = vec![asked(&s)];
    s.cmdline("").unwrap(); // the layout: the current tab
    seen.push(asked(&s));
    s.cmdline("CADCraft PDF").unwrap();
    // Paper, units, orientation, upside down, area, scale, offset, plot styles, table,
    // lineweights, shade plot: Enter at each.
    for _ in 0..11 {
        let p = s.current_prompt().expect("a question");
        assert!(p.default.is_some(), "every question shows a default: {}", p.display());
        seen.push(p.display());
        s.cmdline("").unwrap();
    }
    let file = s.current_prompt().expect("the file question");
    assert!(file.default.as_deref().is_some_and(|d| d.ends_with("-Model.pdf")), "{}", file.display());
    seen.push(file.display());
    s.cmdline(&pdf).unwrap();
    seen.push(asked(&s));
    s.cmdline("").unwrap(); // save: No
    seen.push(asked(&s));
    s.cmdline("").unwrap(); // proceed: Yes
    assert!(s.current_prompt().is_none());
    let order = [
        "layout",
        "device",
        "paper size",
        "paper units",
        "orientation",
        "upside down",
        "plot area",
        "plot scale",
        "plot offset",
        "plot styles",
        "plot style table",
        "lineweights",
        "shade plot",
        "file name",
        "save",
        "go ahead",
    ];
    assert_eq!(seen.len(), order.len(), "{seen:#?}");
    for (q, word) in seen.iter().zip(order) {
        assert!(q.to_lowercase().contains(word), "`{q}` should ask for the {word}");
    }
    // The built-in device's default paper and orientation.
    assert!(is_sheet(media(&pdf), A4_PT, true), "{:?}", media(&pdf));

    // On a layout the defaults are its page setup: Enter everywhere plots it as stored.
    s.execute("pagesetup", &json!({ "layout": "Layout2", "device": "CADCraft PDF", "paper": "A3", "landscape": false })).unwrap();
    let stored = page(&mut s, "Layout2");
    let pdf = out(&dir, "enter-layout.pdf");
    s.cmdline("-PLOT").unwrap();
    s.cmdline("Y").unwrap();
    s.cmdline("Layout2").unwrap();
    assert!(asked(&s).contains("<CADCraft PDF>"), "{}", asked(&s));
    s.cmdline("").unwrap();
    assert!(asked(&s).contains("A3"), "{}", asked(&s));
    let mut layout_questions = Vec::new();
    while !asked(&s).to_lowercase().contains("file name") {
        layout_questions.push(asked(&s).to_lowercase());
        s.cmdline("").unwrap();
    }
    assert!(layout_questions.iter().any(|q| q.contains("<layout>")), "the area defaults to the sheet: {layout_questions:#?}");
    assert!(!layout_questions.iter().any(|q| q.contains("shade plot")), "no shade plot question on a layout: {layout_questions:#?}");
    for word in ["scale the lineweights", "paper space first", "hide paper space"] {
        assert!(layout_questions.iter().any(|q| q.contains(word)), "a layout is asked about {word}: {layout_questions:#?}");
    }
    s.cmdline(&pdf).unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(is_sheet(media(&pdf), A3_PT, false), "{:?}", media(&pdf));
    assert_eq!(page(&mut s, "Layout2"), stored);
}

/// A wrong answer is told and the same question is asked again; so is an answer the plotter
/// cannot honour, which is never accepted without effect.
#[test]
fn a_wrong_answer_asks_the_question_again() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-wrong");
    let pdf = out(&dir, "wrong.pdf");
    s.cmdline("-PLOT").unwrap();
    // Each pair: answers that must be refused at the question, then the answer that moves on.
    let steps: [(&[&str], &str); 14] = [
        (&["maybe"], "Y"),
        (&["No such layout"], "Model"),
        (&["No such device"], "CADCraft PDF"),
        (&["No such paper"], "A4"),
        (&["furlongs"], "M"),
        (&["sideways"], "L"),
        (&["Y"], "N"),          // upside down
        (&["everything"], "E"), // area
        (&["abc", "0=1", "5"], "1=2"),
        (&["left", "1;2"], "0,0"),
        (&["perhaps"], "Y"),     // plot styles
        (&[], "."),              // table
        (&["perhaps"], "Y"),     // lineweights
        (&["H", "V", "R"], "A"), // shade plot
    ];
    for (wrong, right) in steps {
        let question = asked(&s);
        for w in wrong {
            let said = s.log.len();
            s.cmdline(w).unwrap();
            assert_eq!(asked(&s), question, "`{w}` is not an answer here");
            assert!(s.log.len() > said, "`{w}` at `{question}` is told why it is refused");
        }
        s.cmdline(right).unwrap();
        assert_ne!(asked(&s), question, "`{right}` answers `{question}`");
    }
    s.cmdline(&pdf).unwrap();
    // Model space stores no page setup: saving is refused there, not silently dropped.
    let question = asked(&s);
    s.cmdline("Y").unwrap();
    assert_eq!(asked(&s), question);
    s.cmdline("N").unwrap();
    s.cmdline("Y").unwrap();
    assert!(s.current_prompt().is_none());
    assert!(is_sheet(media(&pdf), A4_PT, true), "{:?}", media(&pdf));
}

/// Esc at any question ends the command with nothing plotted, nothing stored and no undo step.
#[test]
fn escape_cancels_and_changes_nothing() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-esc");
    let pdf = out(&dir, "never.pdf");
    let before = page(&mut s, "Layout1");
    let drawing = s.doc().unwrap().clone();

    // -PAGESETUP, cancelled at its last question.
    s.script("-PAGESETUP\nLayout1\nCADCraft PDF\nA3\nM P N L 1=2 0,0 Y\ngrayscale.ctb\nY N N\n").unwrap();
    assert!(asked(&s).to_lowercase().contains("hide paper space"), "{}", asked(&s));
    s.input(Input::Cancel).unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(page(&mut s, "Layout1"), before);

    // -PLOT with saving answered Yes, cancelled at "proceed".
    s.script(&format!("-PLOT Y\nLayout1\nCADCraft PDF\nA3\nM P N L 1=2 0,0 Y\n.\nY N N N\n{pdf}\nY\n")).unwrap();
    assert!(asked(&s).to_lowercase().contains("go ahead"), "{}", asked(&s));
    s.input(Input::Cancel).unwrap();
    assert!(s.current_prompt().is_none());
    assert!(!std::path::Path::new(&pdf).exists(), "nothing was plotted");
    assert_eq!(page(&mut s, "Layout1"), before);
    assert_eq!(*s.doc().unwrap(), drawing, "the drawing is as it was");
    s.undo().unwrap();
    assert!(s.doc().unwrap().model.is_empty(), "undo takes back the line: neither command left an undo step");
}

/// The command ends without a plot where the observed behaviour ends it: no output device, a
/// plot style table that does not exist, and "proceed" answered No (which still saves the page
/// setup when saving was answered Yes).
#[test]
fn the_command_ends_without_a_plot_where_it_should() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-ends");

    // Enter at the device question on a tab without a device.
    s.script("-PLOT Y\nModel\n\n").unwrap();
    assert!(s.current_prompt().is_none(), "no device: the command ends: {:?}", s.current_prompt());
    assert!(s.log.last().is_some_and(|l| l.contains("cannot plot")), "{:?}", s.log.last());

    // An unknown plot style table, also when plot styles were answered No.
    for styles in ["Y", "N"] {
        s.script(&format!("-PLOT Y\nModel\nCADCraft PDF\nA4\nM P N E F C {styles}\nno-such-table.ctb\n")).unwrap();
        assert!(s.current_prompt().is_none(), "an unknown table ends the command: {:?}", s.current_prompt());
        assert!(s.log.last().is_some_and(|l| l.contains("no-such-table.ctb")), "{:?}", s.log.last());
    }

    // Proceed answered No: no file; the page setup is saved because saving was answered Yes.
    let pdf = out(&dir, "declined.pdf");
    let before = page(&mut s, "Layout1");
    s.script(&format!("-PLOT Y\nLayout1\nCADCraft PDF\nA3\nM P N L F 0,0 Y\n.\nY N N N\n{pdf}\nY N\n")).unwrap();
    assert!(s.current_prompt().is_none());
    assert!(!std::path::Path::new(&pdf).exists(), "proceed answered No plots nothing");
    let saved = page(&mut s, "Layout1");
    assert_ne!(saved, before);
    assert!(saved["paper"].as_str().unwrap().contains("A3") && saved["device"] == "CADCraft PDF", "{saved}");

    // The next run on that layout offers the saved answers as its defaults.
    s.script("-PLOT Y\nLayout1\n").unwrap();
    assert!(asked(&s).contains("<CADCraft PDF>"), "{}", asked(&s));
    s.cmdline("").unwrap();
    assert!(asked(&s).contains("A3"), "{}", asked(&s));
    s.input(Input::Cancel).unwrap();
}

/// The answers reach the `plot` command as the parameters they stand for: a typed plot writes
/// the same file as the JSON call with those parameters. The scale is given in the answered
/// paper units, the window by two corners, a named view as its rectangle.
#[test]
fn typed_answers_plot_as_the_same_json_parameters() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-same");
    let same = |s: &mut Session, name: &str, script: &str, params: Value| {
        let typed = out(&dir, &format!("{name}-typed.pdf"));
        let direct = out(&dir, &format!("{name}-json.pdf"));
        s.script(&script.replace("{out}", &typed)).unwrap();
        assert!(s.current_prompt().is_none(), "{name}: the command ended: {:?}", s.current_prompt());
        let mut p = params;
        p["path"] = json!(direct);
        s.execute("plot", &p).unwrap();
        assert_eq!(std::fs::read(&typed).unwrap(), std::fs::read(&direct).unwrap(), "{name}: the typed plot is the JSON plot");
    };
    // One inch on paper for two drawing units, on a sheet the plotter measures in millimetres.
    same(
        &mut s,
        "inches",
        "-PLOT Y\nModel\nCADCraft PDF\nANSI B\nI L N E 1=2 1,0.5 N\n.\nN A\n{out}\nN Y\n",
        json!({ "layout": "Model", "device": "CADCraft PDF", "paper": "ANSI B", "landscape": true, "plotArea": "extents", "fit": false,
            "scale": 12.7, "center": false, "offset": [25.4, 12.7], "plotStyleTable": "None", "lineweights": false }),
    );
    // A window by two corners, with a plot style table.
    same(
        &mut s,
        "window",
        "-PLOT Y\nModel\nCADCraft PDF\nA4\nM P N W 10,5 60,40 F C Y\nmonochrome.ctb\nY A\n{out}\nN Y\n",
        json!({ "layout": "Model", "device": "CADCraft PDF", "paper": "A4", "landscape": false, "plotArea": "window",
            "window": [[10, 5], [60, 40]], "fit": true, "center": true, "plotStyleTable": "monochrome.ctb", "lineweights": true }),
    );
    // A named model space view is its rectangle.
    s.execute("view", &json!({ "option": "window", "name": "Detail", "p1": [10, 10], "p2": [50, 30] })).unwrap();
    let v = s.doc().unwrap().views.iter().find(|v| v.name == "Detail").expect("the view was saved").clone();
    let (lo, hi) = ((v.center.x - v.width / 2.0, v.center.y - v.height / 2.0), (v.center.x + v.width / 2.0, v.center.y + v.height / 2.0));
    same(
        &mut s,
        "view",
        "-PLOT Y\nModel\nCADCraft PDF\nA4\nM P N V\nDetail\nF C Y\n.\nY A\n{out}\nN Y\n",
        json!({ "layout": "Model", "device": "CADCraft PDF", "paper": "A4", "landscape": false, "plotArea": "window",
            "window": [[lo.0, lo.1], [hi.0, hi.1]], "fit": true, "center": true, "plotStyleTable": "None", "lineweights": true }),
    );
    // In a turned view (#3401) a named view is still its own rectangle, and a window is the
    // rectangle square to the screen through the two picked corners.
    s.execute("view.set", &json!({ "center": [0, 0], "height": 100, "twist": 45 })).unwrap();
    same(
        &mut s,
        "view-turned-screen",
        "-PLOT Y
Model
CADCraft PDF
A4
M P N V
Detail
F C Y
.
Y A
{out}
N Y
",
        json!({ "layout": "Model", "device": "CADCraft PDF", "paper": "A4", "landscape": false, "plotArea": "window",
            "window": [[lo.0, lo.1], [hi.0, hi.1]], "twist": 0, "fit": true, "center": true, "plotStyleTable": "None", "lineweights": true }),
    );
    same(
        &mut s,
        "window-turned",
        "-PLOT Y
Model
CADCraft PDF
A4
M P N W 0,0 40,-8 F C Y
.
Y A
{out}
N Y
",
        json!({ "layout": "Model", "device": "CADCraft PDF", "paper": "A4", "landscape": false, "plotArea": "window",
            "window": [[0, 0], [40, -8]], "twist": 45, "fit": true, "center": true, "plotStyleTable": "None", "lineweights": true }),
    );
}

/// A user device made from the built-in PDF device, whose paper `paper` has `margins` (mm).
fn device_with_margins(s: &mut Session, name: &str, paper: &str, margins: [f64; 4]) {
    s.execute("plottermanager", &json!({ "action": "new", "name": name, "from": "CADCraft PDF", "output": "pdf" })).unwrap();
    s.execute("plottermanager", &json!({ "action": "set", "name": name, "paper": { "name": paper, "margins": margins } })).unwrap();
}

/// The layout plotted as its stored page setup says, fitted to the printable area, so that the
/// stored margins show in the file.
fn plot_as_stored(s: &mut Session, layout: &str, path: &str) -> Vec<u8> {
    s.execute("plot", &json!({ "layout": layout, "fit": true, "path": path })).unwrap();
    std::fs::read(path).unwrap()
}

/// Enter at the paper question after a change of device keeps the paper's name but takes the new
/// device's margins for it, in the plot as in the saved page setup: the plot the user approved is
/// the plot the saved page setup gives.
#[test]
fn a_device_change_plots_with_the_margins_it_saves() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-device-margins");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A3", "landscape": true })).unwrap();
    let before = page(&mut s, "Layout1");
    let paper = before["paper"].as_str().unwrap().to_string();
    device_with_margins(&mut s, "Wide margins 3433", &paper, [30.0, 30.0, 30.0, 30.0]);

    let typed = out(&dir, "typed.pdf");
    s.script(&format!("-PLOT Y\nLayout1\nWide margins 3433\n\nM L N L F 0,0 Y\n.\nY N N N\n{typed}\nY Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    let saved = page(&mut s, "Layout1");
    assert_eq!(saved["paper"], before["paper"], "Enter kept the paper");
    assert_ne!(saved["marginsMm"], before["marginsMm"], "the saved page setup has the new device's margins");
    let stored = plot_as_stored(&mut s, "Layout1", &out(&dir, "stored.pdf"));
    assert!(std::fs::read(&typed).unwrap() == stored, "the typed plot is the plot its saved page setup gives");
}

/// Enter at the paper question on the layout's own device sends no paper, so the layout keeps
/// margins that are not the device's: the plot and the saved page setup both keep them.
#[test]
fn enter_at_the_paper_question_keeps_the_layouts_own_margins() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-own-margins");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A3", "landscape": true, "margins": [12, 14, 16, 18] }))
        .unwrap();
    let before = page(&mut s, "Layout1");
    let typed = out(&dir, "typed.pdf");
    s.script(&format!("-PLOT Y\nLayout1\n\n\nM L N L F 0,0 Y\n.\nY N N N\n{typed}\nY Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert_eq!(page(&mut s, "Layout1")["marginsMm"], before["marginsMm"], "the layout keeps its own margins");
    let stored = plot_as_stored(&mut s, "Layout1", &out(&dir, "stored.pdf"));
    assert!(std::fs::read(&typed).unwrap() == stored, "the typed plot is the plot its saved page setup gives");
}

/// Turning the orientation of a layout that keeps its paper turns its margins with the sheet, in
/// the plot as in the saved page setup.
#[test]
fn a_turned_layout_plots_with_the_margins_it_saves() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-turned");
    s.execute("pagesetup", &json!({ "layout": "Layout2", "device": "CADCraft PDF", "paper": "A4", "landscape": false, "margins": [5, 10, 15, 20] }))
        .unwrap();
    let typed = out(&dir, "typed.pdf");
    s.script(&format!("-PLOT Y\nLayout2\n\n\nM L N L F 0,0 Y\n.\nY N N N\n{typed}\nY Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert_eq!(page(&mut s, "Layout2")["landscape"], true);
    let stored = plot_as_stored(&mut s, "Layout2", &out(&dir, "stored.pdf"));
    assert!(std::fs::read(&typed).unwrap() == stored, "the typed plot is the plot its saved page setup gives");
}

/// A Model plot to an SVG device can only be centred (`plot` refuses an offset there): the offset
/// question says so, refuses an offset, and Enter plots. A PDF device keeps the offset 0,0.
#[test]
fn a_model_svg_plot_is_centred_at_the_offset_question() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-svg");
    let svg = out(&dir, "model.svg");
    s.script("-PLOT Y\nModel\nCADCraft SVG\nA4\nM L N E F\n").unwrap();
    let question = asked(&s);
    assert!(question.to_lowercase().contains("offset") && question.contains("<Center>"), "{question}");
    for offset in ["0,0", "5,5"] {
        let said = s.log.len();
        s.cmdline(offset).unwrap();
        assert_eq!(asked(&s), question, "`{offset}` is not available for an SVG plot of model space");
        assert!(s.log.len() > said, "`{offset}` is told why it is refused");
    }
    s.cmdline("").unwrap();
    s.script(&format!("Y\n.\nY A\n{svg}\nN Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert!(std::fs::read(&svg).unwrap_or_else(|e| panic!("{svg}: {e}; {:?}", s.log.last())).starts_with(b"<svg"), "the SVG was plotted");

    s.script("-PLOT Y\nModel\nCADCraft PDF\nA4\nM L N E F\n").unwrap();
    assert!(asked(&s).contains("<0,0>"), "{}", asked(&s));
    s.input(Input::Cancel).unwrap();
}

/// Enter at the paper units question stores the units the question showed: a metric drawing's
/// layout moved to an inch sheet shows Inches, and the scale typed there is saved in inches. A
/// layout that keeps its paper and its units is not given units of its own.
#[test]
fn enter_at_the_units_question_saves_the_units_it_shows() {
    let mut s = session();
    s.execute("setvar", &json!({ "name": "MEASUREMENT", "value": 1 })).unwrap();
    s.script("-PAGESETUP\nLayout1\nCADCraft PDF\nANSI B\n").unwrap();
    assert!(asked(&s).contains("<Inches>"), "{}", asked(&s));
    s.cmdline("").unwrap();
    s.script("L N L 1=2 0,0 Y\n.\nY N N N\n").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    let p = page(&mut s, "Layout1");
    assert!(p["paper"].as_str().unwrap().contains("ANSI B"), "{p}");
    assert!((p["scale"].as_f64().unwrap() - 0.5).abs() < 1e-9, "{p}");
    assert_eq!(p["paperMm"], false, "1=2 was answered in inches, so the saved scale is in inches: {p}");

    let before = page(&mut s, "Layout2");
    assert!(before.get("paperMm").is_none(), "a new layout follows the drawing's units: {before}");
    s.script("-PAGESETUP\nLayout2\nCADCraft PDF\n\n").unwrap();
    assert!(asked(&s).to_lowercase().contains("paper units"), "{}", asked(&s));
    s.cmdline("").unwrap();
    s.script("L N L F 0,0 Y\n.\nY N N N\n").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    let after = page(&mut s, "Layout2");
    assert_eq!(after["paper"], before["paper"]);
    assert!(after.get("paperMm").is_none(), "the layout keeps following the drawing's units: {after}");
}

/// Set the plot area a layout's page setup stores, as a drawing file would have it.
fn store_plot_area(s: &mut Session, layout: &str, area: &str, window: [f64; 4]) {
    let l = s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == layout).expect("the layout");
    l.page.plot_area = area.into();
    l.page.plot_window = window;
}

/// -PLOT on a layout shows the area the plot really covers: the sheet, also when the page setup
/// read from a file stores another area that no plot of a layout honours, or the stored plot window
/// when there is a real one. The areas no layout plots are refused, and Layout is taken over any
/// stored area. -PAGESETUP still shows and keeps what is stored.
#[test]
fn a_layout_is_offered_the_plot_area_it_really_plots() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-layout-area");
    // Something on the sheet, so that a plot shows where the sheet sits.
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("line", &json!({ "points": [[1, 1], [4, 3]] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A4", "landscape": false })).unwrap();
    let sheet = out(&dir, "sheet.pdf");
    s.execute("plot", &json!({ "layout": "Layout1", "fit": false, "scale": 1, "path": sheet })).unwrap();

    // A stored area that changes nothing in a plot (and a window with no size) is the sheet.
    for (area, window) in [("display", [0.0; 4]), ("limits", [0.0; 4]), ("window", [0.0; 4])] {
        store_plot_area(&mut s, "Layout1", area, window);
        s.script("-PLOT Y\nLayout1\n\n\nM P N\n").unwrap();
        let question = asked(&s);
        assert!(question.to_lowercase().contains("plot area") && question.contains("<Layout>"), "stored {area}: {question}");
        for other in ["D", "V"] {
            let said = s.log.len();
            s.cmdline(other).unwrap();
            assert_eq!(asked(&s), question, "stored {area}: `{other}` is not what a layout plots");
            assert!(s.log.len() > said, "`{other}` is told why it is refused");
        }
        let pdf = out(&dir, &format!("{area}.pdf"));
        s.script(&format!("L 1=1 0,0 Y\n.\nY N N N\n{pdf}\nN Y\n")).unwrap();
        assert!(s.current_prompt().is_none(), "stored {area}: the command ended: {:?}", s.current_prompt());
        assert!(std::fs::read(&pdf).unwrap() == std::fs::read(&sheet).unwrap(), "stored {area}: the sheet is what is plotted");
        assert_eq!(page(&mut s, "Layout1")["plotArea"], area, "saving answered No: the stored area stays");
    }

    // Layout answered over an area that ignores the plot offset sits at the offset, as a stored Layout does.
    let offset = [5.0, 6.0];
    let l = s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap();
    l.page.plot_offset = offset;
    let plot = |s: &mut Session, stored: &str| {
        store_plot_area(s, "Layout1", stored, [0.0; 4]);
        let pdf = out(&dir, &format!("{stored}-offset.pdf"));
        s.script("-PLOT Y\nLayout1\n\n\nM P N\nL 1=1\n").unwrap();
        assert!(asked(s).contains("<5,6>"), "stored {stored}: {}", asked(s));
        s.script(&format!("\nY\n.\nY N N N\n{pdf}\nN Y\n")).unwrap();
        assert!(s.current_prompt().is_none(), "stored {stored}: the command ended: {:?}", s.current_prompt());
        std::fs::read(&pdf).unwrap()
    };
    let moved = plot(&mut s, "layout");
    assert!(moved != std::fs::read(&sheet).unwrap(), "the offset moves the sheet");
    assert!(plot(&mut s, "display") == moved, "Layout over a stored Display is moved too");
    s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.plot_offset = [0.0; 2];

    // A real stored window is what the plot covers: it is shown, and Layout plots the sheet instead.
    store_plot_area(&mut s, "Layout1", "window", [0.0, 0.0, 100.0, 50.0]);
    for device in ["CADCraft PDF", "CADCraft PNG", "CADCraft SVG"] {
        s.script(&format!("-PLOT Y\nLayout1\n{device}\n\nM P N\n")).unwrap();
        let question = asked(&s);
        assert!(question.contains("<Window>"), "{device}: {question}");
        s.input(Input::Cancel).unwrap();
    }
    for (area, window) in [("window", [0.0, 0.0, 100.0, 50.0]), ("extents", [0.0; 4])] {
        store_plot_area(&mut s, "Layout1", area, window);
        let pdf = out(&dir, &format!("{area}-as-sheet.pdf"));
        s.script(&format!("-PLOT Y\nLayout1\n\n\nM P N\nL 1=1 0,0 Y\n.\nY N N N\n{pdf}\nN Y\n")).unwrap();
        assert!(s.current_prompt().is_none(), "stored {area}: the command ended: {:?}", s.current_prompt());
        assert!(std::fs::read(&pdf).unwrap() == std::fs::read(&sheet).unwrap(), "stored {area}: Layout plots the sheet");
        assert_eq!(page(&mut s, "Layout1")["plotArea"], area, "saving answered No: the stored area stays");
    }

    // Stored extents are what the plot covers too (#3821): shown.
    store_plot_area(&mut s, "Layout1", "extents", [0.0; 4]);
    s.script("-PLOT Y\nLayout1\n\n\nM P N\n").unwrap();
    let question = asked(&s);
    assert!(question.contains("<Extents>"), "{question}");
    s.input(Input::Cancel).unwrap();

    // -PAGESETUP shows what the file stored and keeps it unless Layout is answered.
    store_plot_area(&mut s, "Layout1", "extents", [0.0; 4]);
    s.script("-PAGESETUP\nLayout1\n\n\nM P N\n").unwrap();
    assert!(asked(&s).contains("<Extents>"), "{}", asked(&s));
    s.cmdline("").unwrap();
    s.script("1=1 0,0 Y\n.\nY N N N\n").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert_eq!(page(&mut s, "Layout1")["plotArea"], "extents");
}

/// An SVG plot of a layout places the saved window by the stored centring and plot offset, so
/// -PLOT asks about them there; for saved extents it shows the whole sheet, and offers that.
#[test]
fn an_svg_device_places_a_layouts_saved_window_but_plots_the_sheet_for_saved_extents() {
    use cadcraft_engine::doc::geom::Vec3;
    use cadcraft_engine::doc::{Common, EntityKind, Line, Space};
    let mut s = session();
    let dir = TempDir::new("dash-plot-svg-layout");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft SVG", "paper": "A4", "landscape": false })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let line = EntityKind::Line(Line { a: Vec3::new(10.0, 10.0, 0.0), b: Vec3::new(60.0, 40.0, 0.0) });
    s.doc_mut().unwrap().add(&paper, Common::default(), line).unwrap();
    let store = |s: &mut Session, area: &str, window: [f64; 4]| {
        store_plot_area(s, "Layout1", area, window);
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        (page.center, page.plot_offset) = (false, [20.0, 15.0]);
    };

    // A saved window: the stored offset is the default, and an answered one is plotted.
    store(&mut s, "window", [0.0, 0.0, 100.0, 50.0]);
    let plot = |s: &mut Session, name: &str, answer: &str| -> Vec<u8> {
        s.script("-PLOT Y\nLayout1\n\n\nM P N\n\n1=1\n").unwrap();
        assert!(asked(s).contains("<20,15>"), "{}", asked(s));
        s.cmdline(answer).unwrap();
        let path = out(&dir, name);
        s.script(&format!("Y\n.\nY N N N\n{path}\nN Y\n")).unwrap();
        assert!(s.current_prompt().is_none(), "{name}: the command ended: {:?}", s.current_prompt());
        std::fs::read(&path).unwrap()
    };
    let stored = plot(&mut s, "stored.svg", "");
    let moved = plot(&mut s, "moved.svg", "5,5");
    assert_ne!(stored, moved, "the answered offset is plotted");

    // Saved extents: the sheet is what is plotted, so Layout is offered and takes no offset.
    store(&mut s, "extents", [0.0; 4]);
    s.script("-PLOT Y\nLayout1\n\n\nM P N\n").unwrap();
    let question = asked(&s);
    assert!(question.contains("<Layout>"), "{question}");
    s.cmdline("E").unwrap();
    assert_eq!(asked(&s), question, "an SVG plot does not place the extents");
    s.script("\n1=1\n").unwrap();
    let question = asked(&s);
    assert!(question.contains("<0,0>"), "{question}");
    s.cmdline("5,5").unwrap();
    assert_eq!(asked(&s), question, "the sheet plots in place");
    s.input(Input::Cancel).unwrap();
}

/// #5351: a window or the extents of a layout answered to -PLOT is what the `plot` command makes of
/// the same `plotArea`; saved with the plot, or answered to -PAGESETUP, it is what the layout stores.
#[test]
fn a_layout_takes_a_window_or_its_extents() {
    use cadcraft_engine::doc::geom::Vec3;
    use cadcraft_engine::doc::{Common, EntityKind, Line, Space};
    let mut s = session();
    let dir = TempDir::new("dash-plot-layout-window");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A4", "landscape": false })).unwrap();
    for (a, b) in [((10.0, 10.0), (60.0, 40.0)), ((90.0, 80.0), (150.0, 200.0))] {
        let line = EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
        s.doc_mut().unwrap().add(&Space::Paper("Layout1".into()), Common::default(), line).unwrap();
    }
    let stored = |s: &mut Session| {
        let p = page(s, "Layout1");
        (p["plotArea"].clone(), p["plotWindow"].clone())
    };
    let window = json!([[5, 5], [70, 50]]);
    for device in ["CADCraft PDF", "CADCraft PNG", "CADCraft SVG"] {
        let ext = device[9..].to_lowercase();
        for (answer, area) in [("W 5,5 70,50", "window"), ("E", "extents")] {
            store_plot_area(&mut s, "Layout1", "layout", [0.0; 4]);
            let typed = out(&dir, &format!("typed-{area}.{ext}"));
            s.script(&format!("-PLOT Y\nLayout1\n{device}\n\nM P N\n")).unwrap();
            let question = asked(&s);
            s.script(&format!("{answer}\n")).unwrap();
            if (ext.as_str(), area) == ("svg", "extents") {
                assert_eq!(asked(&s), question, "an SVG plot does not place the extents");
                s.input(Input::Cancel).unwrap();
                continue;
            }
            s.script(&format!("2=1 7,8 Y\n.\nY N N N\n{typed}\nN Y\n")).unwrap();
            assert!(s.current_prompt().is_none(), "{device} {area}: the command ended: {:?}", s.current_prompt());
            assert_eq!(stored(&mut s).0, "layout", "saving answered No: the stored area stays");
            let sent = out(&dir, &format!("sent-{area}.{ext}"));
            s.execute(
                "plot",
                &json!({ "layout": "Layout1", "device": device, "path": sent, "plotArea": area, "window": window, "fit": false, "scale": 2, "center": false, "offset": [7, 8], "plotStyleTable": "None" }),
            )
            .unwrap();
            assert!(std::fs::read(&typed).unwrap() == std::fs::read(&sent).unwrap(), "{device} {area}");
        }
    }

    // Saved with the plot; the next one shows the stored corners, and Enter takes them.
    let plot = |s: &mut Session, name: &str, area: &str, save: &str| {
        let path = out(&dir, name);
        s.script(&format!("-PLOT Y\nLayout1\nCADCraft PDF\n\nM P N\n{area}F 0,0 Y\n.\nY N N N\n{path}\n{save} Y\n")).unwrap();
        assert!(s.current_prompt().is_none(), "{name}: the command ended: {:?}", s.current_prompt());
        std::fs::read(&path).unwrap()
    };
    let first = plot(&mut s, "first.pdf", "W 70,50 5,5\n", "Y");
    assert_eq!(stored(&mut s), (json!("window"), json!([5.0, 5.0, 70.0, 50.0])), "the corners are stored lower left first");
    s.script("-PLOT Y\nLayout1\n\n\nM P N\nW\n").unwrap();
    assert!(asked(&s).contains("<5,5>"), "{}", asked(&s));
    s.cmdline("").unwrap();
    assert!(asked(&s).contains("<70,50>"), "{}", asked(&s));
    s.input(Input::Cancel).unwrap();
    assert!(plot(&mut s, "corners.pdf", "W\n\n\n", "N") == first && plot(&mut s, "kept.pdf", "\n", "N") == first);

    // The corners are the sheet's also when the Model tab is on screen with a UCS of its own.
    assert_eq!(s.space(), Space::Model);
    s.execute("ucs", &json!({ "origin": [100, 30] })).unwrap();
    assert!(plot(&mut s, "ucs.pdf", "W 5,5 70,50\n", "N") == first, "a UCS of the Model tab does not move the window");

    // -PAGESETUP stores the same, and a window needs a width and a height.
    s.script("-PAGESETUP\nLayout1\n\n\nM P N\nW 1,2\n").unwrap();
    let question = asked(&s);
    s.cmdline("1,9").unwrap();
    assert_eq!(asked(&s), question, "a window without a width is refused");
    s.script("30,40 1=1 C Y\n.\nY N N N\n").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert_eq!(stored(&mut s), (json!("window"), json!([1.0, 2.0, 30.0, 40.0])));
    assert_eq!(page(&mut s, "Layout1")["center"], true);
    s.script("-PAGESETUP\nLayout1\n\n\nM P N\nE 1=1 C Y\n.\nY N N N\n").unwrap();
    assert_eq!(stored(&mut s).0, "extents");
    for refused in ["D", "V"] {
        s.script("-PAGESETUP\nLayout1\n\n\nM P N\n").unwrap();
        let question = asked(&s);
        s.cmdline(refused).unwrap();
        assert_eq!(asked(&s), question, "`{refused}` is not an area of a layout");
        s.input(Input::Cancel).unwrap();
    }
}

/// A file name whose type is not what the device writes is refused at the file question, which
/// is asked again; a name without a type still gets the device's.
#[test]
fn a_file_type_the_device_does_not_write_is_refused_at_the_file_question() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-file-type");
    s.script("-PLOT Y\nModel\nCADCraft PDF\nA4\nM L N E F C Y\n.\nY A\n").unwrap();
    let question = asked(&s);
    assert!(question.to_lowercase().contains("file name"), "{question}");
    for wrong in ["sheet.svg", "sheet.PNG", "sheet.dwg"] {
        let said = s.log.len();
        s.cmdline(&out(&dir, wrong)).unwrap();
        assert_eq!(asked(&s), question, "`{wrong}` is not a file the PDF device writes");
        assert!(s.log.len() > said, "`{wrong}` is told why it is refused");
    }
    s.cmdline(&out(&dir, "sheet")).unwrap();
    assert!(asked(&s).to_lowercase().contains("save"), "{}", asked(&s));
    s.script("N Y\n").unwrap();
    assert!(s.current_prompt().is_none());
    assert!(is_sheet(media(&out(&dir, "sheet.pdf")), A4_PT, true));
    assert!(!std::path::Path::new(&out(&dir, "sheet.svg")).exists() && !std::path::Path::new(&out(&dir, "sheet.PNG")).exists());

    // The short form asks the same question.
    s.script("-PLOT N\nModel\n\nCADCraft PNG\n").unwrap();
    let question = asked(&s);
    s.cmdline(&out(&dir, "short.pdf")).unwrap();
    assert_eq!(asked(&s), question, "the PNG device does not write a PDF");
    s.input(Input::Cancel).unwrap();
}

/// Save answered Yes and the plot answered Yes: a plot that fails saves nothing, so the page
/// setup never holds answers whose plot the user did not get.
#[test]
fn a_failed_plot_saves_no_page_setup() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-failed");
    // A folder stands where the file should be written.
    let taken = out(&dir, "taken.pdf");
    std::fs::create_dir_all(&taken).unwrap();
    let before = page(&mut s, "Layout1");
    s.script(&format!("-PLOT Y\nLayout1\nCADCraft PDF\nA3\nM P N L F 0,0 Y\n.\nY N N N\n{taken}\nY Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert!(std::path::Path::new(&taken).is_dir(), "nothing was plotted over the folder");
    assert_eq!(page(&mut s, "Layout1"), before, "the failed plot saved nothing");
    assert!(!s.log.iter().any(|l| l.contains("saved")), "{:?}", s.log);
}

/// Drawing limits without an area cannot be plotted: Limits is refused at the plot area question
/// and not at the end of the command.
#[test]
fn limits_without_an_area_are_refused_at_the_area_question() {
    let mut s = session();
    s.execute("limits", &json!({ "min": [0, 0], "max": [0, 9] })).unwrap();
    s.script("-PLOT Y\nModel\nCADCraft PDF\nA4\nM L N\n").unwrap();
    let question = asked(&s);
    assert!(question.to_lowercase().contains("plot area"), "{question}");
    let said = s.log.len();
    s.cmdline("L").unwrap();
    assert_eq!(asked(&s), question, "limits without an area are not a plot area");
    assert!(s.log.len() > said);
    s.cmdline("E").unwrap();
    assert_ne!(asked(&s), question);
    s.input(Input::Cancel).unwrap();
}

/// A layout on a sheet of its own size (a road strip, #4080) keeps that sheet when -PLOT and
/// -PAGESETUP are answered with Enter at the paper question: the device has no paper of that
/// name, and its default paper must not replace the sheet.
#[test]
fn enter_keeps_a_custom_sheet_on_the_layouts_device() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-custom-sheet");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF" })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "width": 594, "height": 5000, "landscape": true, "margins": [12, 14, 16, 18] })).unwrap();
    let before = page(&mut s, "Layout1");
    let typed = out(&dir, "strip.pdf");
    s.script(&format!("-PLOT Y\nLayout1\n\n\nM L N L F 0,0 Y\n.\nY N N N\n{typed}\nY Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    // 594 x 5000 mm in points, short side first.
    let strip_pt = (594.0 / 25.4 * 72.0, 5000.0 / 25.4 * 72.0);
    assert!(is_sheet(media(&typed), strip_pt, true), "{:?}", media(&typed));
    let saved = page(&mut s, "Layout1");
    for key in ["paper", "widthMm", "heightMm", "landscape", "marginsMm"] {
        assert_eq!(saved[key], before[key], "-PLOT kept the layout's {key}");
    }
    s.script("-PAGESETUP\nLayout1\n\n\nM L N L F 0,0 Y\n.\nY N N N\n").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    let saved = page(&mut s, "Layout1");
    for key in ["paper", "widthMm", "heightMm", "landscape", "marginsMm"] {
        assert_eq!(saved[key], before[key], "-PAGESETUP kept the layout's {key}");
    }
    // A file can name a paper the devices have for a sheet of another size: the size decides,
    // also when the plot answers another device that has that paper.
    s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.paper = "ISO A4 (210.00 x 297.00 MM)".into();
    s.execute(
        "plottermanager",
        &json!({ "action": "new", "name": "Strip PDF 4080", "from": "CADCraft PDF", "output": "pdf", "orientation": "portrait" }),
    )
    .unwrap();
    let named = out(&dir, "named.pdf");
    // Enter at the orientation question too: the sheet keeps its own.
    s.script(&format!("-PLOT Y\nLayout1\nStrip PDF 4080\n\nM\n\nN L F 0,0 Y\n.\nY N N N\n{named}\nY Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert!(is_sheet(media(&named), strip_pt, true), "{:?}", media(&named));
    assert_eq!(page(&mut s, "Layout1")["heightMm"], before["heightMm"]);
    // On another device, a paper named at the question replaces the sheet, in the device's own
    // orientation.
    s.execute(
        "plottermanager",
        &json!({ "action": "new", "name": "Portrait PDF 4080", "from": "CADCraft PDF", "output": "pdf", "orientation": "portrait" }),
    )
    .unwrap();
    let a4 = out(&dir, "a4.pdf");
    s.script(&format!("-PLOT Y\nLayout1\nPortrait PDF 4080\nA4\nM\n\nN L F 0,0 Y\n.\nY N N N\n{a4}\nY Y\n")).unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert!(is_sheet(media(&a4), (210.0 / 25.4 * 72.0, 297.0 / 25.4 * 72.0), false), "{:?}", media(&a4));
}

/// The saved "Center the plot" and plot offset move the extents a layout plots (#3821): `plot` with
/// only the layout, the device and the file takes them from the page setup, as the issue's call does.
#[test]
fn a_saved_extents_plot_follows_the_centre_flag_and_the_plot_offset() {
    use cadcraft_engine::doc::geom::Vec3;
    use cadcraft_engine::doc::{Common, EntityKind, Line, Space};
    let mut s = session();
    let dir = TempDir::new("dash-plot-saved-extents");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A4", "landscape": true })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let line = EntityKind::Line(Line { a: Vec3::new(10.0, 10.0, 0.0), b: Vec3::new(60.0, 40.0, 0.0) });
    s.doc_mut().unwrap().add(&paper, Common::default(), line).unwrap();
    let plotted = |s: &mut Session, name: &str, area: &str, center: bool, offset: [f64; 2]| {
        store_plot_area(s, "Layout1", area, [0.0; 4]);
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        (page.center, page.plot_offset, page.scale_to_fit) = (center, offset, false);
        let path = out(&dir, name);
        s.execute("plot", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "path": path })).unwrap();
        std::fs::read(&path).unwrap()
    };
    let centred = plotted(&mut s, "centred.pdf", "extents", true, [0.0, 0.0]);
    let corner = plotted(&mut s, "corner.pdf", "extents", false, [0.0, 0.0]);
    let moved = plotted(&mut s, "moved.pdf", "extents", false, [10.0, 0.0]);
    assert_ne!(centred, corner, "not centred, the extents leave the centre");
    assert_ne!(corner, moved, "the plot offset moves them");
    // Only the saved offset moves a whole sheet.
    let sheet_a = plotted(&mut s, "sheet_a.pdf", "layout", true, [0.0, 0.0]);
    let sheet_b = plotted(&mut s, "sheet_b.pdf", "layout", false, [10.0, 0.0]);
    let sheet_c = plotted(&mut s, "sheet_c.pdf", "layout", true, [10.0, 0.0]);
    assert!(sheet_a != sheet_c && sheet_b == sheet_c);
}

/// The detailed -PLOT and -PAGESETUP offset question on a layout with stored extents offers the
/// placement the page setup stores, takes another offset (which -PLOT plots at and -PAGESETUP
/// stores), and switches from Extents to the sheet without losing the offset question (#3821).
#[test]
fn the_offset_question_of_a_layout_with_stored_extents_follows_the_stored_placement() {
    use cadcraft_engine::doc::geom::Vec3;
    use cadcraft_engine::doc::{Common, EntityKind, Line, Space};
    let mut s = session();
    let dir = TempDir::new("dash-plot-stored-offset");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A4", "landscape": false })).unwrap();
    let paper = Space::Paper("Layout1".into());
    let line = EntityKind::Line(Line { a: Vec3::new(10.0, 10.0, 0.0), b: Vec3::new(60.0, 40.0, 0.0) });
    s.doc_mut().unwrap().add(&paper, Common::default(), line).unwrap();
    let store = |s: &mut Session, area: &str, center: bool, offset: [f64; 2]| {
        store_plot_area(s, "Layout1", area, [0.0; 4]);
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        (page.center, page.plot_offset) = (center, offset);
    };
    // -PLOT to the offset question, then the rest; `answer` is typed at the offset question.
    let plot = |s: &mut Session, name: &str, answer: &str| -> (String, Vec<u8>) {
        s.script("-PLOT Y\nLayout1\n\n\nM P N\nE 1=1\n").unwrap();
        let question = asked(s);
        s.cmdline(answer).unwrap();
        let path = out(&dir, name);
        s.script(&format!("Y\n.\nY N N N\n{path}\nN Y\n")).unwrap();
        assert!(s.current_prompt().is_none(), "{name}: the command ended: {:?}", s.current_prompt());
        (question, std::fs::read(&path).unwrap())
    };
    store(&mut s, "extents", false, [20.0, 15.0]);
    let (question, saved) = plot(&mut s, "saved.pdf", "");
    assert!(question.to_lowercase().contains("offset") && question.contains("<20,15>"), "the stored offset is the default: {question}");
    // 0,0 is an answer too, not the default left in: the extents sit at the printable corner.
    let (_, corner) = plot(&mut s, "corner.pdf", "0,0");
    assert_ne!(corner, saved, "the answered 0,0 is plotted, not the stored 20,15");
    store(&mut s, "extents", false, [0.0, 0.0]);
    let (question, stored_corner) = plot(&mut s, "stored_corner.pdf", "");
    assert!(question.contains("<0,0>"), "{question}");
    assert!(corner == stored_corner, "the answer 0,0 plots as a stored 0,0 does");
    // Another offset is taken, and centring is the stored default when it is stored.
    store(&mut s, "extents", false, [20.0, 15.0]);
    let (_, moved) = plot(&mut s, "moved.pdf", "5,5");
    assert!(moved != saved && moved != corner, "an offset answered on stored extents is plotted");
    store(&mut s, "extents", true, [20.0, 15.0]);
    let (question, centred) = plot(&mut s, "centred.pdf", "");
    assert!(question.contains("<Center>"), "{question}");
    let (_, keyword) = plot(&mut s, "keyword.pdf", "C");
    assert!(centred == keyword && centred != saved, "Center plots the extents centred");
    let (_, off_centre) = plot(&mut s, "off_centre.pdf", "20,15");
    assert!(off_centre == saved, "an answered offset beats the stored centring");
    // A stored window is placed the same way.
    store_plot_area(&mut s, "Layout1", "window", [0.0, 0.0, 100.0, 50.0]);
    s.script("-PLOT Y\nLayout1\n\n\nM P N\n\n1=1\n").unwrap();
    assert!(asked(&s).contains("<Center>"), "{}", asked(&s));
    s.input(Input::Cancel).unwrap();
    // -PAGESETUP stores the answered placement on the layout.
    store(&mut s, "extents", true, [0.0, 0.0]);
    s.script("-PAGESETUP\nLayout1\n\n\nM P N\n\n1=1 7,8 Y\n.\nY N N N\n").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    let p = page(&mut s, "Layout1");
    assert_eq!((&p["center"], &p["plotOffset"]), (&json!(false), &json!([7.0, 8.0])), "{p}");
    s.script("-PAGESETUP\nLayout1\n\n\nM P N\n\n1=1 C Y\n.\nY N N N\n").unwrap();
    let p = page(&mut s, "Layout1");
    assert_eq!((&p["center"], &p["plotOffset"]), (&json!(true), &json!([7.0, 8.0])), "{p}");
    // A stored pair the plots refuse is shown as 0,0, the offset Enter plots at.
    for bad in [[5.0, f64::NAN], [5.0, 1e12]] {
        store(&mut s, "extents", false, bad);
        s.script("-PLOT Y\nLayout1\n\n\nM P N\nE 1=1\n").unwrap();
        assert!(asked(&s).contains("<0,0>"), "{bad:?}: {}", asked(&s));
        s.input(Input::Cancel).unwrap();
    }
    // An SVG page setup still edits stored Extents.
    store(&mut s, "extents", true, [5.0, 2.0]);
    s.script("-PAGESETUP\nLayout1\nCADCraft SVG\n\nM P N\n\n1=1\n").unwrap();
    assert!(asked(&s).contains("<Center>"), "an SVG page keeps its stored placement: {}", asked(&s));
    s.input(Input::Cancel).unwrap();
    // Switching to Layout exposes the offset even when the extents were centred.
    s.script("-PAGESETUP\nLayout1\n\n\nM P N\nL 1=1\n").unwrap();
    let question = asked(&s);
    s.script("0,0 Y\n.\nY N N N\n").unwrap();
    let p = page(&mut s, "Layout1");
    assert_eq!(p["plotArea"], "layout");
    assert_eq!(p["plotOffset"], json!([0.0, 0.0]), "{question}");
    assert!(question.contains("<5,2>"), "{question}");
    // Keeping Layout with Enter also stores a new answer, converted from inches.
    s.script("-PAGESETUP\nLayout1\n\n\nI P N\n\n1=1 0.5,0.25 Y\n.\nY N N N\n").unwrap();
    assert_eq!(page(&mut s, "Layout1")["plotOffset"], json!([12.7, 6.35]));
}

#[test]
fn a_changed_paper_uses_the_same_sheet_offset_before_and_after_saving() {
    let mut s = session();
    let dir = TempDir::new("sheet-offset-paper");
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let line = s.execute("line", &json!({"points": [[10, 10], [60, 40]]})).unwrap();
    let wide = "Wide (318 x 192 MM)";
    s.execute("plottermanager", &json!({"action": "new", "name": "Sheet PDF", "from": "CADCraft PDF", "output": "pdf"})).unwrap();
    s.execute("plottermanager", &json!({"action": "set", "name": "Sheet PDF", "paper": {"name": wide, "width": 318, "height": 192}})).unwrap();
    s.execute(
        "pagesetup",
        &json!({
            "layout": "Layout1", "device": "Sheet PDF", "paper": wide,
            "landscape": true, "paperUnits": "mm", "plotArea": "layout", "plotOffset": [5, 2]
        }),
    )
    .unwrap();
    // Each new paper is in its native orientation. The previous paper would swap the axes.
    let mut change_paper = |paper: &str, orientation: &str| {
        s.script(&format!("-PLOT Y\nLayout1\n\n{paper}\nM {orientation} N L 1=1\n")).unwrap();
        let question = asked(&s);
        assert!(question.contains("<5,2>"), "{question}");
        let first = out(&dir, &format!("first-{orientation}.pdf"));
        s.script(&format!("\nY\n.\nY N N N\n{first}\nY Y\n")).unwrap();
        assert!(s.current_prompt().is_none());
        let next = out(&dir, &format!("next-{orientation}.pdf"));
        s.execute("plot", &json!({"layout": "Layout1", "path": next})).unwrap();
        let printed = std::fs::read(first).unwrap();
        assert!(printed == std::fs::read(&next).unwrap(), "saving {paper} moved the line");
        next
    };
    let portrait = change_paper("A4", "P");
    assert!(is_sheet(media(&portrait), A4_PT, false));
    let landscape = change_paper(wide, "L");
    assert!(is_sheet(media(&landscape), (192.0 * 72.0 / 25.4, 318.0 * 72.0 / 25.4), true));
    // Check the prompted offset against the line moved by hand.
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotOffset": [0, 0]})).unwrap();
    s.execute("move", &json!({"handles": line["handles"], "delta": [5, 2]})).unwrap();
    let reference = out(&dir, "reference.pdf");
    s.execute("plot", &json!({"layout": "Layout1", "path": reference})).unwrap();
    assert!(std::fs::read(reference).unwrap() == std::fs::read(landscape).unwrap(), "the line prints at the offset shown");
}

#[test]
fn the_sheet_offset_question_accepts_only_the_offset_that_will_print() {
    let mut s = session();
    let dir = TempDir::new("sheet-offset");
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.execute("line", &json!({"points": [[10, 10], [60, 40]]})).unwrap();
    s.execute(
        "pagesetup",
        &json!({
            "layout": "Layout1", "device": "CADCraft PDF", "paper": "A4", "landscape": false,
            "plotArea": "layout", "paperUnits": "mm", "center": true, "plotOffset": [5, 2]
        }),
    )
    .unwrap();
    let start = "-PLOT Y\nLayout1\n\n\nM P N L 1=1\n";
    let mut prints = Vec::new();
    for (name, answer) in [("default.pdf", ""), ("typed.pdf", "5,2")] {
        s.script(start).unwrap();
        let question = asked(&s);
        assert!(question.contains("<5,2>"), "{question}");
        for wrong in ["0,0", "2,5"] {
            let said = s.log.len();
            s.cmdline(wrong).unwrap();
            assert_eq!(asked(&s), question);
            assert!(s.log.iter().skip(said).any(|line| line.contains("5,2")));
        }
        s.cmdline(answer).unwrap();
        let path = out(&dir, name);
        s.script(&format!("Y\n.\nY N N N\n{path}\nN Y\n")).unwrap();
        prints.push(std::fs::read(path).unwrap());
    }
    assert!(prints[0] == prints[1]);
    assert_eq!(page(&mut s, "Layout1")["plotOffset"], json!([5.0, 2.0]));
    for (device, units, scale, shown) in
        [("CADCraft PNG", "I", "1=1", "0.19685,0.07874"), ("CADCraft SVG", "M", "1=1", "0,0"), ("CADCraft PDF", "M", "F", "0,0")]
    {
        s.script(&format!("-PLOT Y\nLayout1\n{device}\n\n{units} P N L {scale}\n")).unwrap();
        let question = asked(&s);
        assert!(question.contains(&format!("<{shown}>")), "{question}");
        s.cmdline("5,2").unwrap();
        assert_eq!(asked(&s), question);
        s.cmdline(shown).unwrap();
        assert_ne!(asked(&s), question);
        s.input(Input::Cancel).unwrap();
    }
    for bad in [[5.0, f64::NAN], [1e12, 2.0]] {
        s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.plot_offset = bad;
        s.script(start).unwrap();
        assert!(asked(&s).contains("<0,0>"));
        s.input(Input::Cancel).unwrap();
    }
}

/// Render actual files for the different ways the commands choose a paper and a scale.
/// Use low resolution for the six PNG plots to keep the debug build fast.
#[test]
fn saved_layout_offsets_match_a_line_drawn_in_place_on_every_output() {
    use cadcraft_engine::doc::geom::Vec3;
    use cadcraft_engine::doc::{Common, EntityKind, Line, Space};
    // The last sheet has no file rotation. The dialog sends its sorted dimensions,
    // which on their own would lose the wide media name's rotation 0.
    for (custom, landscape, dx, dy) in [(false, false, 7.0, 13.0), (false, true, 13.0, 7.0), (true, true, 7.0, 13.0)] {
        let make = |x: f64, y: f64, offset| {
            let mut s = session();
            let mut setup = json!({"layout": "Layout1", "landscape": landscape, "paperUnits": "mm", "plotArea": "layout",
                "scaleToFit": false, "plotOffset": offset, "lineweights": false, "plotTransparency": false});
            if custom {
                setup["width"] = json!(318);
                setup["height"] = json!(192);
                setup["margins"] = json!([0, 0, 0, 0]);
            } else {
                setup["paper"] = json!("A4");
            }
            s.execute("pagesetup", &setup).unwrap();
            let line = EntityKind::Line(Line { a: Vec3::new(x, y, 0.0), b: Vec3::new(x + 37.0, y, 0.0) });
            s.doc_mut().unwrap().add(&Space::Paper("Layout1".into()), Common::default(), line).unwrap();
            s
        };
        let mut moved = make(32.0, 41.0, [7.0, 13.0]);
        let mut reference = make(32.0 + dx, 41.0 + dy, [0.0, 0.0]);
        let mut dialog =
            json!({"layout": "Layout1", "landscape": landscape, "fit": false, "device": "None", "lineweights": false, "plotTransparency": false});
        if custom {
            dialog["width"] = json!(192);
            dialog["height"] = json!(318);
            dialog["margins"] = json!([0, 0, 0, 0]);
        } else {
            dialog["paper"] = json!("A4");
        }
        let named = json!({"layout": "Layout1"});
        for (cmd, params) in [
            ("exportpdf", named.clone()),
            ("plot", named),
            ("plot", dialog),
            ("plot", json!({"layout": "Layout1", "device": "None", "output": "png", "resolution": 50})),
            ("preview", json!({"layout": "Layout1", "width": 420, "fit": false})),
        ] {
            let expected = reference.execute(cmd, &params).unwrap();
            let got = moved.execute(cmd, &params).unwrap();
            assert!(expected["data"].is_string() && got["data"] == expected["data"], "{cmd} {params}, custom {custom}, landscape {landscape}");
        }
    }
}

/// The corners of a sheet that is not on screen are the sheet's, whichever way they are typed: the
/// UCS of the Model tab neither moves nor turns them, `*` for the WCS included.
#[test]
fn corners_typed_for_a_sheet_off_screen_ignore_the_ucs() {
    let mut s = session();
    let dir = TempDir::new("dash-plot-off-screen");
    s.execute("pagesetup", &json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A4", "landscape": false })).unwrap();
    s.execute("ucs", &json!({ "origin": [100, 30] })).unwrap();
    s.execute("ucs", &json!({ "option": "z", "angle": 30 })).unwrap();
    let want = (json!("window"), json!([5.0, 5.0, 70.0, 50.0]));
    let typed = ["5,5 70,50", "*5,5 *70,50", "5,5 @65,45", "*5,5 @*65,45", "70,50 @-65,-45"];
    // The points of a point modifier are the sheet's too, and so are the axes it works along.
    let modified =
        ["M2P 0,0 10,10 70,50", "FROM 1,1 @4,4 70,50", ".X 5,99 99,5 70,50", "5,5 .Y 1,50 70,1", "TK 5,1 5.5,5  70,50", "TK 1,5 <0 4  70,50"];
    for (i, corners) in typed.iter().chain(&modified).enumerate() {
        let path = out(&dir, &format!("{i}.pdf"));
        let plot = format!("-PLOT Y\nLayout1\nCADCraft PDF\n\nM P N\nW {corners}\nF 0,0 Y\n.\nY N N N\n{path}\nY Y\n");
        for script in [plot, format!("-PAGESETUP\nLayout1\n\n\nM P N\nW {corners} 1=1 C Y\n.\nY N N N\n")] {
            store_plot_area(&mut s, "Layout1", "layout", [0.0; 4]);
            s.script(&script).unwrap();
            assert!(s.current_prompt().is_none(), "{script}: the command ended: {:?}", s.current_prompt());
            let p = page(&mut s, "Layout1");
            assert_eq!((p["plotArea"].clone(), p["plotWindow"].clone()), want, "{script}");
        }
    }
}

/// Enter at both corners takes the stored window, also one as small as a file can hold.
#[test]
fn a_tiny_stored_window_is_kept_by_enter() {
    let mut s = session();
    store_plot_area(&mut s, "Layout1", "window", [0.0, 0.0, 5e-10, 1.0]);
    s.script("-PAGESETUP\nLayout1\n\n\nM P N\nW\n").unwrap();
    s.cmdline("").unwrap();
    let second = asked(&s);
    s.cmdline("").unwrap();
    assert_ne!(asked(&s), second, "the window is taken");
    s.input(Input::Cancel).unwrap();
}

/// Corners given as LISP points, by a routine's `command` or an expression typed at the prompt, are
/// the sheet's as typed ones are, whatever the UCS of the Model tab.
#[test]
fn lisp_points_for_a_sheet_off_screen_ignore_the_ucs() {
    let mut s = session();
    s.execute("ucs", &json!({ "origin": [100, 30] })).unwrap();
    s.execute("ucs", &json!({ "option": "z", "angle": 30 })).unwrap();
    let routine = r#"(command "_.-PAGESETUP" "Layout1" "" "" "M" "P" "N" "W" '(5 5) '(70 50) "1=1" "C" "Y" "." "Y" "N" "N" "N")"#;
    for by_command in [true, false] {
        store_plot_area(&mut s, "Layout1", "layout", [0.0; 4]);
        if by_command {
            s.cmdline(routine).unwrap();
        } else {
            s.script("-PAGESETUP\nLayout1\n\n\nM P N\nW\n").unwrap();
            s.cmdline("(list 5 5)").unwrap();
            s.cmdline("(list 70 50)").unwrap();
            s.script("1=1 C Y\n.\nY N N N\n").unwrap();
        }
        assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
        let p = page(&mut s, "Layout1");
        assert_eq!((&p["plotArea"], &p["plotWindow"]), (&json!("window"), &json!([5.0, 5.0, 70.0, 50.0])), "by `command`: {by_command}");
    }
}

/// A relative second corner starts from the stored first corner that Enter took.
#[test]
fn a_relative_corner_starts_from_the_corner_enter_took() {
    let mut s = session();
    store_plot_area(&mut s, "Layout1", "window", [5.0, 5.0, 70.0, 50.0]);
    s.script("-PAGESETUP\nLayout1\n\n\nM P N\nW\n\n@60,40 1=1 C Y\n.\nY N N N\n").unwrap();
    assert!(s.current_prompt().is_none(), "the command ended: {:?}", s.current_prompt());
    assert_eq!(page(&mut s, "Layout1")["plotWindow"], json!([5.0, 5.0, 65.0, 45.0]));
}
