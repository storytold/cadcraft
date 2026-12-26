//! The user's plot style folder: STYLESMANAGER keeps tables there for every drawing, and a layout
//! that chooses one takes a copy into the drawing, which no longer depends on the file.
//!
//! Its own test binary, like `plotters.rs`: the folder is process-wide and must be the in-memory
//! one before any session reads the real settings folder. Each test uses its own table names.
//! The folder here treats names as macOS and Windows disks do: `a.json` and `A.json` are one file.

#[path = "support/temp_dir.rs"]
mod temp_dir;

use cadcraft_doc::PlotStyleTable;
use cadcraft_engine::Session;
use cadcraft_engine::cmd::plotstyle_folder::{PlotStyleStore, set_plot_style_store};
use serde_json::{Value, json};
use temp_dir::TempDir;

static FILES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// A folder in memory whose names ignore case, as on a default macOS or Windows disk: writing
/// `a.json` over an existing `A.json` replaces that file and keeps its spelling.
fn folder() -> PlotStyleStore {
    fn files() -> std::sync::MutexGuard<'static, Vec<(String, String)>> {
        FILES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    PlotStyleStore {
        location: || None,
        list: || Ok(files().iter().map(|(n, _)| n.clone()).collect()),
        read: |n| files().iter().find(|(f, _)| f.eq_ignore_ascii_case(n)).map(|(_, t)| t.clone()).ok_or_else(|| format!("{n}: no such file")),
        write: |n, t| {
            let mut f = files();
            match f.iter_mut().find(|(x, _)| x.eq_ignore_ascii_case(n)) {
                Some(x) => x.1 = t.to_string(),
                None => f.push((n.to_string(), t.to_string())),
            }
            Ok(())
        },
        delete: |n| {
            // A file this folder refuses to remove, as a locked or read-only file would be.
            if n.starts_with("stuck") {
                return Err(format!("{n}: refused"));
            }
            let mut f = files();
            let before = f.len();
            f.retain(|(x, _)| !x.eq_ignore_ascii_case(n));
            if f.len() == before { Err(format!("{n}: no such file")) } else { Ok(()) }
        },
    }
}

fn session() -> Session {
    set_plot_style_store(folder());
    Session::new()
}

fn tables(s: &mut Session) -> Vec<Value> {
    s.execute("stylesmanager", &json!({})).unwrap()["tables"].as_array().unwrap().clone()
}

fn source(s: &mut Session, name: &str) -> Option<String> {
    tables(s).iter().find(|t| t["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))).map(|t| t["source"].as_str().unwrap().to_string())
}

fn style_color(s: &Session, name: &str, aci: u8) -> Option<String> {
    cadcraft_doc::plot_style_table(s.doc().unwrap(), name).and_then(|t| t.by_color(aci).and_then(|st| st.color).map(|c| c.hex()))
}

#[test]
fn a_folder_table_reaches_every_drawing() {
    let mut a = session();
    let r = a.execute("stylesmanager", &json!({"action": "new", "name": "every", "where": "folder", "from": "monochrome.ctb"})).unwrap();
    assert_eq!(r["name"], "every.ctb", "the ending follows the kind");
    assert_eq!(source(&mut a, "every.ctb").as_deref(), Some("folder"));
    assert!(a.doc().unwrap().plot_style_tables.is_empty(), "the drawing itself is unchanged");
    // A drawing opened later sees it too.
    let mut b = Session::new();
    assert_eq!(source(&mut b, "every.ctb").as_deref(), Some("folder"));
    // The same name again is refused.
    assert!(a.execute("stylesmanager", &json!({"action": "new", "name": "every.ctb", "where": "folder"})).is_err());
    // Names a file can't have are refused.
    assert!(a.execute("stylesmanager", &json!({"action": "new", "name": "../up", "where": "folder"})).is_err());
}

#[test]
fn a_layout_takes_a_copy_that_no_longer_depends_on_the_file() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "copied.ctb", "where": "folder"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotStyleTable": "copied.ctb"})).unwrap();
    assert_eq!(source(&mut s, "copied.ctb").as_deref(), Some("drawing"), "the layout took the table into the drawing");
    // Changing the folder's file leaves the drawing's copy as it is.
    s.execute("stylesmanager", &json!({"action": "set", "name": "copied.ctb", "where": "folder", "style": {"name": "Color_1", "color": "#112233"}}))
        .unwrap();
    assert!(style_color(&s, "copied.ctb", 1).is_none(), "the drawing still plots with its own copy");
    let file = cadcraft_doc::plot_style_folder_table("copied.ctb").unwrap();
    assert!(file.by_color(1).and_then(|x| x.color).is_some(), "the file has the edit");
    // Without `where`, an edit goes to the drawing's copy, and undo takes it back.
    s.execute("stylesmanager", &json!({"action": "set", "name": "copied.ctb", "style": {"name": "Color_2", "color": "#445566"}})).unwrap();
    assert!(style_color(&s, "copied.ctb", 2).is_some());
    assert!(cadcraft_doc::plot_style_folder_table("copied.ctb").unwrap().by_color(2).and_then(|x| x.color).is_none(), "the file is untouched");
    s.undo().unwrap();
    assert!(style_color(&s, "copied.ctb", 2).is_none());
    // Choosing the table again doesn't replace the drawing's copy with the file.
    s.execute("pagesetup", &json!({"layout": "Layout2", "plotStyleTable": "copied.ctb"})).unwrap();
    assert!(style_color(&s, "copied.ctb", 1).is_none());
}

#[test]
fn the_drawing_wins_over_a_folder_table_of_the_same_name() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "both.ctb", "where": "folder", "from": "monochrome.ctb"})).unwrap();
    assert_eq!(source(&mut s, "both.ctb").as_deref(), Some("folder"));
    s.execute("stylesmanager", &json!({"action": "new", "name": "both.ctb"})).unwrap();
    assert_eq!(source(&mut s, "both.ctb").as_deref(), Some("drawing"));
    assert!(style_color(&s, "both.ctb", 1).is_none(), "the drawing's version is the one used");
}

/// A table made to be used at once (`freeInDrawing`, as the plot style table menus' New... does)
/// can't go in the folder under a name the drawing holds: the drawing's table would be used.
#[test]
fn a_folder_table_made_for_use_cant_take_a_name_the_drawing_holds() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "inuse.ctb"})).unwrap();
    let new = json!({"action": "new", "name": "inuse.ctb", "where": "folder", "freeInDrawing": true});
    assert!(s.execute("stylesmanager", &new).is_err());
    assert!(cadcraft_doc::plot_style_folder_table("inuse.ctb").is_none(), "nothing is written to the folder");
}

/// The same for a rename (`freeInDrawing`, as the manager passes for the table a waiting Plot
/// dialog chose): the folder table keeps its name.
#[test]
fn a_folder_rename_for_use_cant_take_a_name_the_drawing_holds() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "heldhere.ctb"})).unwrap();
    s.execute("stylesmanager", &json!({"action": "new", "name": "inthefolder.ctb", "where": "folder"})).unwrap();
    let rename = json!({"action": "rename", "name": "inthefolder.ctb", "to": "heldhere.ctb", "where": "folder", "freeInDrawing": true});
    assert!(s.execute("stylesmanager", &rename).is_err());
    assert!(cadcraft_doc::plot_style_folder_table("inthefolder.ctb").is_some(), "the folder table keeps its name");
    assert!(cadcraft_doc::plot_style_folder_table("heldhere.ctb").is_none());
}

#[test]
fn renaming_the_file_leaves_the_drawing_alone() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "before.stb", "where": "folder"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotStyleTable": "before.stb"})).unwrap();
    let r = s.execute("stylesmanager", &json!({"action": "rename", "name": "before.stb", "to": "after", "where": "folder"})).unwrap();
    assert_eq!(r["name"], "after.stb");
    assert_eq!(source(&mut s, "after.stb").as_deref(), Some("folder"));
    assert_eq!(source(&mut s, "before.stb").as_deref(), Some("drawing"), "the drawing keeps its copy under the old name");
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.plot_style_table, "before.stb");
    // Renaming the drawing's table moves this drawing's layouts with it.
    let r = s.execute("stylesmanager", &json!({"action": "rename", "name": "before.stb", "to": "mine"})).unwrap();
    assert_eq!(r["layouts"], 1);
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.plot_style_table, "mine.stb");
    // A named table can't take a colour-dependent name, and built-in tables can't be renamed.
    assert!(s.execute("stylesmanager", &json!({"action": "rename", "name": "after.stb", "to": "x.ctb"})).is_err());
    assert!(s.execute("stylesmanager", &json!({"action": "rename", "name": "monochrome.ctb", "to": "mine"})).is_err());
}

#[test]
fn delete_from_the_folder_leaves_the_drawings_copy() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "gone.ctb", "where": "folder", "from": "monochrome.ctb"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotStyleTable": "gone.ctb"})).unwrap();
    s.execute("stylesmanager", &json!({"action": "delete", "name": "gone.ctb", "where": "folder"})).unwrap();
    assert_eq!(source(&mut s, "gone.ctb").as_deref(), Some("drawing"), "the layout still plots with its copy");
    assert!(style_color(&s, "gone.ctb", 1).is_some());
    assert!(s.execute("stylesmanager", &json!({"action": "delete", "name": "gone.ctb", "where": "folder"})).is_err());
}

#[test]
fn reload_reads_files_added_outside_and_skips_bad_ones() {
    let mut s = session();
    let store = folder();
    let named = PlotStyleTable::named("whatever", "", Vec::new());
    (store.write)("outside.json", &named.to_file_text()).unwrap();
    (store.write)("wrongkind.ctb.json", &named.to_file_text()).unwrap();
    (store.write)("broken.ctb.json", "not a table").unwrap();
    let r = s.execute("stylesmanager", &json!({"action": "reload"})).unwrap();
    let names: Vec<&str> = r["tables"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"outside.stb"), "named after the file, with its kind's ending: {names:?}");
    assert!(!names.iter().any(|n| n.starts_with("wrongkind") || n.starts_with("broken")), "{names:?}");
    let warnings = r["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w.as_str().unwrap().contains("wrongkind")) && warnings.iter().any(|w| w.as_str().unwrap().contains("broken")),
        "{warnings:?}"
    );
}

/// File hooks for the tests that save or plot (the hooks are process-wide, so both share one set).
/// The writer refuses a drawing whose layout names a table the drawing doesn't carry.
fn with_io() -> Session {
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |_, _| Err("no reader in this test".into()),
        write: |d, _| {
            let missing = d.layouts.iter().any(|l| {
                let n = l.page.plot_style_table.trim();
                n.eq_ignore_ascii_case("carried.ctb") && !d.plot_style_tables.iter().any(|t| t.name.eq_ignore_ascii_case(n))
            });
            if missing { Err("the layout's table is not in the drawing".into()) } else { Ok(b"0\nEOF\n".to_vec()) }
        },
        plot: Some(|_, _, _| Ok(b"%PDF-1.4".to_vec())),
    });
    session()
}

#[test]
fn plotting_with_a_folder_table_takes_it_into_the_drawing() {
    let mut s = with_io();
    s.execute("stylesmanager", &json!({"action": "new", "name": "plotted.ctb", "where": "folder"})).unwrap();
    // A preview (an image with no file) takes nothing.
    s.execute("plot", &json!({"layout": "Model", "output": "png", "plotStyleTable": "plotted.ctb"})).unwrap();
    s.execute("plot", &json!({"layout": "Model", "output": "png", "path": null, "plotStyleTable": "plotted.ctb"})).unwrap();
    assert_eq!(source(&mut s, "plotted.ctb").as_deref(), Some("folder"));
    assert!(s.doc().unwrap().model_page.is_none());
    // A plot from Model takes a copy, and Model remembers the table for the next plot.
    s.execute("plot", &json!({"layout": "Model", "plotStyleTable": "plotted.ctb"})).unwrap();
    assert_eq!(source(&mut s, "plotted.ctb").as_deref(), Some("drawing"));
    assert_eq!(model_table(&s), "plotted.ctb");
    assert_eq!(cadcraft_render::paper::model_page(s.doc().unwrap()).plot_style_table, "plotted.ctb", "the next Model plot starts from it");
    s.undo().unwrap();
    assert_eq!(model_table(&s), "");
}

/// A plot without plot styles (the Plot dialog's "Plot with plot styles" off) names the table it
/// leaves out: Model keeps the one it remembers, and a folder table is not copied.
#[test]
fn a_plot_without_plot_styles_changes_no_table() {
    let mut s = with_io();
    s.execute("pagesetup", &json!({"layout": "Model", "plotStyleTable": "monochrome.ctb"})).unwrap();
    s.execute("stylesmanager", &json!({"action": "new", "name": "unused.ctb", "where": "folder"})).unwrap();
    s.execute("plot", &json!({"layout": "Model", "plotStyleTable": "unused.ctb", "plotWithStyles": false})).unwrap();
    assert_eq!(model_table(&s), "monochrome.ctb");
    assert_eq!(source(&mut s, "unused.ctb").as_deref(), Some("folder"));
}

fn model_table(s: &Session) -> String {
    s.doc().unwrap().model_page.as_ref().map(|m| m.plot_style_table.clone()).unwrap_or_default()
}

#[test]
fn model_keeps_only_its_plot_style_table() {
    let mut s = session();
    s.execute("pagesetup", &json!({"layout": "model", "plotStyleTable": "monochrome.ctb"})).unwrap();
    assert_eq!(model_table(&s), "monochrome.ctb");
    assert!(s.execute("pagesetup", &json!({"layout": "Model", "paper": "A3"})).is_err(), "Model keeps no paper");
    s.execute("pagesetup", &json!({"layout": "Model", "plotStyleTable": "None"})).unwrap();
    assert_eq!(model_table(&s), "");
}

#[test]
fn saving_puts_the_folder_tables_the_layouts_use_into_the_file() {
    let mut s = with_io();
    s.execute("stylesmanager", &json!({"action": "new", "name": "carried.ctb", "where": "folder"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotStyleTable": "carried.ctb"})).unwrap();
    // A drawing whose layout names the folder table without a copy (one made before copies were kept).
    s.execute("stylesmanager", &json!({"action": "delete", "name": "carried.ctb", "where": "drawing"})).unwrap();
    assert_eq!(source(&mut s, "carried.ctb").as_deref(), Some("folder"));
    let dir = TempDir::new("carried");
    s.execute("saveas", &json!({"path": dir.path_str("carried.dxf")})).unwrap();
    assert_eq!(source(&mut s, "carried.ctb").as_deref(), Some("drawing"), "the save took the table into the drawing");
}

#[test]
fn renaming_a_folder_table_by_case_keeps_it() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "Office.ctb", "where": "folder", "from": "monochrome.ctb"})).unwrap();
    s.execute("stylesmanager", &json!({"action": "rename", "name": "Office.ctb", "to": "office.ctb", "where": "folder"})).unwrap();
    let names: Vec<String> = tables(&mut s).iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect();
    assert!(names.iter().any(|n| n == "office.ctb"), "the table is still there, spelt the new way: {names:?}");
    assert!(style_color(&s, "office.ctb", 1).is_some(), "with its styles");
}

#[test]
fn a_file_named_without_its_kind_is_edited_and_deleted_in_place() {
    let mut s = session();
    (folder().write)("loose.json", &PlotStyleTable::named("whatever", "", Vec::new()).to_file_text()).unwrap();
    s.execute("stylesmanager", &json!({"action": "reload"})).unwrap();
    s.execute("stylesmanager", &json!({"action": "set", "name": "loose.stb", "where": "folder", "description": "edited"})).unwrap();
    assert_eq!(cadcraft_doc::plot_style_folder_table("loose.stb").unwrap().description, "edited", "the edit is the table the folder holds");
    s.execute("stylesmanager", &json!({"action": "delete", "name": "loose.stb", "where": "folder"})).unwrap();
    assert!(source(&mut s, "loose.stb").is_none(), "no file holds it any more");
}

#[test]
fn renaming_the_drawings_table_moves_model_with_it() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "modelold.ctb"})).unwrap();
    s.execute("pagesetup", &json!({"layout": "Model", "plotStyleTable": "modelold.ctb"})).unwrap();
    s.execute("stylesmanager", &json!({"action": "rename", "name": "modelold.ctb", "to": "modelnew"})).unwrap();
    assert_eq!(model_table(&s), "modelnew.ctb");
}

#[test]
fn a_pdf_of_model_alone_remembers_its_table_from_a_layout_tab() {
    let mut s = with_io();
    s.execute("stylesmanager", &json!({"action": "new", "name": "frompaper.ctb", "where": "folder"})).unwrap();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    s.execute("plot", &json!({"layouts": ["Model"], "plotStyleTable": "frompaper.ctb"})).unwrap();
    assert_eq!(model_table(&s), "frompaper.ctb", "Model is the sheet plotted");
}

#[test]
fn a_refused_plot_leaves_the_drawing_as_it_was() {
    let mut s = with_io();
    s.execute("stylesmanager", &json!({"action": "new", "name": "refused.ctb", "where": "folder"})).unwrap();
    let dir = TempDir::new("refused");
    let out = std::path::PathBuf::from(dir.path_str("out"));
    std::fs::create_dir(&out).unwrap();
    let roots = cadcraft_engine::file_access::AutomationRoots::new(None, Some(&out)).unwrap();
    let undo = s.state().unwrap().undo.len();
    cadcraft_engine::file_access::confine(roots.as_ref(), || {
        let outside = dir.path_str("elsewhere.pdf");
        assert!(s.execute("plot", &json!({"layout": "Model", "path": outside, "plotStyleTable": "refused.ctb"})).is_err());
        assert!(s.execute("plot", &json!({"layout": "Layout1", "path": outside, "plotStyleTable": "refused.ctb"})).is_err());
    });
    assert_eq!(model_table(&s), "", "Model still has no table");
    assert_eq!(source(&mut s, "refused.ctb").as_deref(), Some("folder"), "the drawing took no copy");
    assert_eq!(s.state().unwrap().undo.len(), undo, "and no undo step");
}

#[test]
fn new_copies_the_table_from_the_place_chosen() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "twice.ctb", "where": "folder"})).unwrap();
    s.execute("stylesmanager", &json!({"action": "set", "name": "twice.ctb", "where": "folder", "style": {"name": "Color_1", "color": "#ff0000"}}))
        .unwrap();
    s.execute("stylesmanager", &json!({"action": "new", "name": "twice.ctb"})).unwrap();
    let from = |s: &mut Session, name: &str, place: &str| {
        s.execute("stylesmanager", &json!({"action": "new", "name": name, "from": "twice.ctb", "fromWhere": place})).unwrap();
        style_color(s, name, 1)
    };
    let export = |s: &mut Session, place: &str| {
        s.execute("stylesmanager", &json!({"action":"save","name":"twice.ctb","where":place})).unwrap()["text"].clone()
    };
    assert_ne!(export(&mut s, "folder"), export(&mut s, "drawing"));
    let folder = from(&mut s, "fromfolder.ctb", "folder");
    let drawing = from(&mut s, "fromdrawing.ctb", "drawing");
    assert!(folder.is_some(), "the folder's table, with its red Color_1");
    assert_ne!(folder, drawing, "each copy is of the table chosen");
}

#[test]
fn plotting_model_again_with_its_table_leaves_no_undo_step() {
    let mut s = with_io();
    s.execute("stylesmanager", &json!({"action": "new", "name": "again.ctb", "where": "folder"})).unwrap();
    let undo = |s: &Session| s.state().unwrap().undo.len();
    let plot = |s: &mut Session, table: &str| s.execute("plot", &json!({"layout": "Model", "plotStyleTable": table})).unwrap();
    let before = undo(&s);
    plot(&mut s, "None");
    assert_eq!(undo(&s), before, "no table, as before: nothing to undo");
    plot(&mut s, "again.ctb");
    let after_first = undo(&s);
    assert!(after_first > before, "the first plot keeps the table, and can be undone");
    plot(&mut s, "again.ctb");
    assert_eq!(undo(&s), after_first, "the same table again: nothing to undo");
}

#[test]
fn a_folder_rename_that_cant_remove_the_old_file_keeps_one_copy() {
    let mut s = session();
    s.execute("stylesmanager", &json!({"action": "new", "name": "stuck.ctb", "where": "folder"})).unwrap();
    assert!(s.execute("stylesmanager", &json!({"action": "rename", "name": "stuck.ctb", "to": "freed", "where": "folder"})).is_err());
    assert_eq!(source(&mut s, "stuck.ctb").as_deref(), Some("folder"), "the table keeps its old name");
    assert!(source(&mut s, "freed.ctb").is_none(), "and isn't held twice");
}
