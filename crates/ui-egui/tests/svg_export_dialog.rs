//! EXPORT to an SVG file asks whether the picture states its true size and has a background.
//! In a binary of its own: it installs the real writers, which are process-wide, and other tests
//! install stand-ins.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{ImageBackground, IoHooks, NotedIo, set_io, set_layered_io, set_noted_io};
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn harness(path: &std::path::Path) -> Harness<'static, CadApp> {
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
    set_noted_io(NotedIo {
        write: |d, name, o| {
            let background = match o.background {
                ImageBackground::White => cadcraft_io::svg::SvgBackground::White,
                ImageBackground::Transparent => cadcraft_io::svg::SvgBackground::Transparent,
            };
            let options = cadcraft_io::svg::SvgOptions { background, true_size: o.true_size };
            cadcraft_io::write_framed_noted_with_svg(d, name, None, options).map_err(|e| e.to_string())
        },
        plot: |d, space, opts| cadcraft_io::plotter::plot_noted(d, space, opts).map_err(|e| e.to_string()),
    });
    set_layered_io(|d, name, o| {
        let background = match o.image.background {
            ImageBackground::White => cadcraft_io::svg::SvgBackground::White,
            ImageBackground::Transparent => cadcraft_io::svg::SvgBackground::Transparent,
        };
        let svg = cadcraft_io::svg::SvgOptions { background, true_size: o.image.true_size };
        let options = cadcraft_io::svg::SvgLayerOptions { svg, layer_groups: o.layer_groups };
        cadcraft_io::write_framed_noted_with_layers(d, name, None, options).map_err(|e| e.to_string())
    });
    let path = path.to_string_lossy().into_owned();
    let services = Services { pick_save: Some(Box::new(move |_: &str| Some(path.clone()))), ..Services::default() };
    let mut app = CadApp::new(Session::new(), services);
    app.run("line", json!({ "points": [[0, 0], [30, 20]] })).unwrap();
    app.start("export");
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h
}

fn file(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("cadcraft-export-{}-{name}.svg", std::process::id()))
}

#[test]
fn the_keyboard_exports_the_picture_and_escape_writes_nothing() {
    let path = file("plain");
    let mut h = harness(&path);
    assert!(!path.exists(), "the window asks before the file is written");
    assert!(h.get_by_role_and_label(Role::Button, "Export SVG").is_focused());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Transparent background").is_none() && !path.exists());

    h.state_mut().start("export");
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let svg = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(svg.contains("<polyline"), "{svg}");
    assert!(h.query_by_label("Transparent background").is_none(), "the window closes");
}

#[test]
fn a_failed_export_keeps_the_window_and_its_choices() {
    let folder = file("folder");
    // A file where the folder should be: the export cannot write there.
    std::fs::write(&folder, "x").unwrap();
    let path = folder.join("part.svg");
    let mut h = harness(&path);
    h.get_by_role_and_label(Role::CheckBox, "True size for a laser cutter or CAM").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::CheckBox, "One group for each layer").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Export SVG").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Export failed").is_some());

    std::fs::remove_file(&folder).unwrap();
    std::fs::create_dir(&folder).unwrap();
    h.get_by_role_and_label(Role::Button, "Export SVG").click();
    h.run_steps(3);
    let svg = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(svg.contains("mm\""), "the second try still asks for the true size: {svg}");
    assert!(svg.contains("inkscape:label=\"0\""), "and for the layer groups: {svg}");
}
