//! Named profiles (Options ▸ Profiles, `options.profile`): added, copied, renamed, made current,
//! deleted, reset, exported and imported; kept across restarts; and the Profiles tab driving them
//! with real clicks and typing.

use std::path::PathBuf;

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::Color32;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use cadcraft_ui_egui::options::FIRST;

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn profiles_are_added_switched_renamed_deleted_exported_and_imported() {
    let dir = temp_dir("options_profiles_json");
    let mut a = app();
    assert_eq!(a.run("options.profile", json!({})).unwrap(), json!({"current": FIRST, "profiles": [FIRST]}));
    assert!(a.ui.dialog.is_none(), "JSON calls never open dialogs");

    // Add copies the current settings; Set Current keeps the old profile's and applies the new.
    a.run("options", json!({"PICKBOX": 7, "modelBackground": "#ffffff"})).unwrap();
    a.run("options.profile", json!({"action": "add", "name": "Office"})).unwrap();
    a.run("options", json!({"PICKBOX": 3, "modelBackground": null})).unwrap();
    a.ui.show_toolbar = false;
    a.run("options.profile", json!({"action": "set", "name": "office"})).unwrap();
    assert!(!a.ui.show_toolbar, "the bars are in no profile");
    assert_eq!(a.profiles.current, "Office", "names match in any case");
    assert_eq!(a.session.settings.pickbox, 7.0);
    assert_eq!(a.options.model_background, Some(Color32::WHITE));
    a.run("options.profile", json!({"action": "set", "name": FIRST})).unwrap();
    assert_eq!(a.session.settings.pickbox, 3.0);
    assert_eq!(a.options.model_background, None);

    // The interface language belongs to no profile.
    a.run("options", json!({"interfaceLanguage": "it"})).unwrap();
    a.run("options.profile", json!({"action": "set", "name": "Office"})).unwrap();
    assert_eq!(a.run("options", json!({})).unwrap()["interfaceLanguage"], "it");
    a.run("options.profile", json!({"action": "set", "name": FIRST})).unwrap();

    // Rename and copy; names are unique, and the current profile can't be deleted.
    a.run("options.profile", json!({"action": "rename", "name": "Office", "newName": "Studio"})).unwrap();
    a.run("options.profile", json!({"action": "copy", "name": "Studio", "newName": "Studio B"})).unwrap();
    for bad in [
        json!({"action": "add", "name": "studio"}),
        json!({"action": "rename", "name": "Studio", "newName": "Studio B"}),
        json!({"action": "delete", "name": FIRST}),
        json!({"action": "set", "name": "Nobody"}),
        json!({"action": "add", "name": ""}),
        json!({"action": "add", "name": "a\nb"}),
        json!({"action": "add", "name": "x".repeat(65)}),
        json!({"action": "fly"}),
        json!({"action": 3}),
        json!({"action": "import", "text": "{\"format\": \"other\"}"}),
        json!({"action": "import", "text": "not json"}),
        json!({"action": "import", "text": "x".repeat(300 * 1024)}),
        json!({"action": "import"}),
        json!({"action": "export", "name": "Studio", "path": ""}),
    ] {
        let before = a.run("options.profile", json!({})).unwrap();
        assert!(a.run("options.profile", bad.clone()).is_err(), "{}", bad.to_string().get(..80).unwrap_or_default());
        assert_eq!(a.run("options.profile", json!({})).unwrap(), before);
    }
    a.run("options.profile", json!({"action": "delete", "name": "Studio B"})).unwrap();

    // Export to a file and import it back, as a new name since Studio is taken.
    let file = dir.join("studio.json");
    a.run("options.profile", json!({"action": "export", "name": "Studio", "path": file.to_string_lossy()})).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"format\": \"cadcraft-profile\"") && text.contains("\"PICKBOX\": 7.0"), "{text}");
    let r = a.run("options.profile", json!({"action": "import", "path": file.to_string_lossy()})).unwrap();
    assert_eq!(r["name"], "Studio (2)");
    // Importing only adds the profile: what is in use waits for Set Current.
    assert_eq!((a.profiles.current.as_str(), a.session.settings.pickbox), (FIRST, 3.0));
    let r = a.run("options.profile", json!({"action": "import", "text": text, "name": "Site"})).unwrap();
    assert_eq!(r["name"], "Site");
    let exported = a.run("options.profile", json!({"action": "export", "name": "Site"})).unwrap();
    assert!(exported["text"].as_str().is_some_and(|t| t.contains("\"name\": \"Site\"")));

    // The profiles survive a restart.
    let mut b = app();
    b.load_profile(&a.profile_json());
    assert_eq!(b.run("options.profile", json!({})).unwrap(), a.run("options.profile", json!({})).unwrap());
    b.run("options.profile", json!({"action": "set", "name": "Site"})).unwrap();
    assert_eq!(b.session.settings.pickbox, 7.0);
    // Reset puts a profile back to the defaults.
    b.run("options.profile", json!({"action": "reset"})).unwrap();
    assert_eq!(b.session.settings.pickbox, 3.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hostile_saved_profiles_are_capped_and_skipped() {
    let many: serde_json::Map<String, serde_json::Value> = (0..200).map(|i| (format!("P{i}"), json!({"PICKBOX": 3}))).collect();
    let mut a = app();
    a.load_profile(&json!({"profileName": "\n", "profiles": many}).to_string());
    assert_eq!(a.profiles.current, FIRST, "a bad name is skipped");
    assert_eq!(a.profiles.names().len(), cadcraft_ui_egui::options::MAX_PROFILES);
    let mut b = app();
    b.load_profile(r#"{"profiles": {"A": "not settings", "": {}, "B": [1]}}"#);
    assert_eq!(b.profiles.names(), vec![FIRST.to_string()]);
    // A saved profile with a bad setting still applies the rest.
    let mut c = app();
    c.load_profile(r#"{"profiles": {"Odd": {"PICKBOX": 9, "GRIPSIZE": "big", "theme": "sepia"}}}"#);
    c.run("options.profile", json!({"action": "set", "name": "Odd"})).unwrap();
    assert_eq!(c.session.settings.pickbox, 9.0);
}

/// What is kept can be saved, exported and read back: settings past that are refused.
#[test]
fn a_profile_holds_no_more_than_its_file_does() {
    let mut a = app();
    let long = "図".repeat(1000);
    a.run("options", json!({"QNEWTEMPLATE": long})).unwrap();
    a.run("options.profile", json!({"action": "add", "name": "Long path"})).unwrap();
    let mut b = app();
    b.load_profile(&a.profile_json());
    b.run("options.profile", json!({"action": "set", "name": "Long path"})).unwrap();
    assert_eq!(b.run("options", json!({})).unwrap()["QNEWTEMPLATE"], long, "a path counts in characters");

    a.run("options", json!({"dimDefaults": {"DIMPOST": "x".repeat(300_000)}})).unwrap();
    for p in [
        json!({"action": "add", "name": "Big"}),
        json!({"action": "copy", "name": FIRST, "newName": "Big"}),
        json!({"action": "export"}),
        json!({"action": "set", "name": "Long path"}),
    ] {
        let why = a.run("options.profile", p.clone()).unwrap_err();
        assert!(why.contains("too large"), "{p}: {why}");
    }
    assert_eq!(a.run("options.profile", json!({})).unwrap(), json!({"current": FIRST, "profiles": [FIRST, "Long path"]}));
}

/// A profile of the longest name keeps it, and only one that has to be numbered loses its end.
#[test]
fn an_imported_profile_keeps_its_whole_name() {
    let name = "N".repeat(64);
    let text = json!({"format": "cadcraft-profile", "version": 1, "name": name, "settings": {"PICKBOX": 8}}).to_string();
    let mut a = app();
    for whole in [true, false] {
        let got = a.run("options.profile", json!({"action": "import", "text": text})).unwrap()["name"].clone();
        assert_eq!(got == name, whole, "{got}");
    }
}

/// What the larger pick box had highlighted is looked up again.
#[test]
fn switching_to_the_defaults_refreshes_the_drawing() {
    let mut a = app();
    a.run("options", json!({"PICKBOX": 9})).unwrap();
    a.run("options.profile", json!({"action": "add", "name": "Plain"})).unwrap();
    a.run("options.profile", json!({"action": "reset", "name": "Plain"})).unwrap();
    let before = a.session.state().unwrap().revision;
    a.run("options.profile", json!({"action": "set", "name": "Plain"})).unwrap();
    assert_ne!(a.session.state().unwrap().revision, before);
}

/// With `CADCRAFT_OPTIONS_SHOTS` set to a folder, the dialog is rendered there for a look.
const SHOTS: &str = "CADCRAFT_OPTIONS_SHOTS";

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    let builder = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1400.0, 900.0));
    let builder = if std::env::var_os(SHOTS).is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

fn click(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// Type `name` over the profile name in the field labelled `label`, which has the keyboard, and
/// press Enter.
fn type_name(h: &mut Harness<'static, CadApp>, label: &str, name: &str) {
    assert!(h.get_by_role_and_label(Role::TextInput, label).accesskit_node().is_focused(), "{label} takes the keyboard");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.input_mut().events.push(egui::Event::Text(name.into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn shot(h: &mut Harness<'static, CadApp>, name: &str) {
    if let Some(dir) = std::env::var_os(SHOTS).map(std::path::PathBuf::from) {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join(name)).unwrap();
    }
}

#[test]
fn switching_profiles_leaves_the_drawing_and_the_panels_alone() {
    let mut a = app();
    a.session.new_drawing(true);
    a.run("options", json!({"PICKBOX": 7, "SNAPUNIT": [5, 5], "dimStyle": {"DIMTXT": 9}, "commandLineWidth": 700})).unwrap();
    a.run("options.profile", json!({"action": "add", "name": "Office"})).unwrap();
    a.run("options", json!({"PICKBOX": 3, "SNAPUNIT": [2, 2], "dimStyle": {"DIMTXT": 4}, "commandLineWidth": 900})).unwrap();
    a.run("ui.panel.properties", json!({})).unwrap();
    let drawing = a.session.doc().unwrap().clone();
    let panels = a.ui.docking.clone();
    a.run("options.profile", json!({"action": "set", "name": "Office"})).unwrap();
    assert_eq!(a.session.settings.pickbox, 7.0);
    assert!(*a.session.doc().unwrap() == drawing, "the drawing keeps its dimension style and spacing");
    assert!(a.ui.docking == panels && a.ui.cmdline_width == Some(900.0), "the panels keep their arrangement");
}

#[test]
fn profile_files_stay_in_the_folders_automation_was_given() {
    use cadcraft_engine::file_access::{AutomationRoots, confine};
    let (inside, outside) = (temp_dir("options_profiles_root"), temp_dir("options_profiles_outside"));
    let roots = AutomationRoots::new(Some(&inside), Some(&inside)).unwrap();
    let mut a = app();
    let file = |dir: &std::path::Path| dir.join("office.json").to_string_lossy().to_string();
    let kept = outside.join("kept.json");
    a.run("options.profile", json!({"action": "export", "path": kept.to_string_lossy()})).unwrap();
    confine(roots.as_ref(), || {
        assert!(a.run("options.profile", json!({"action": "export", "path": file(&outside)})).is_err());
        assert!(a.run("options.profile", json!({"action": "import", "path": kept.to_string_lossy()})).is_err());
        a.run("options.profile", json!({"action": "export", "path": file(&inside)})).unwrap();
        a.run("options.profile", json!({"action": "import", "path": file(&inside)})).unwrap();
    });
    assert!(!outside.join("office.json").exists(), "nothing written outside");
    assert_eq!(a.profiles.names().len(), 2, "only the file inside was read");
    let _ = (std::fs::remove_dir_all(&inside), std::fs::remove_dir_all(&outside));
}

#[test]
fn a_profile_file_from_elsewhere_is_held_to_what_a_profile_is() {
    let mut a = app();
    let folder = "/somewhere/else";
    let text = json!({"format": "cadcraft-profile", "version": 1, "name": "Theirs", "settings": {
        "PICKBOX": 8, "SaveFilePath": folder, "QNEWTEMPLATE": "/somewhere/else.dwt", "reset": true, "junk": "x".repeat(50_000), "theme": "sepia",
    }});
    let reply = a.run("options.profile", json!({"action": "import", "text": text.to_string()})).unwrap();
    let ignored: Vec<&str> = reply["ignored"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    for name in ["SaveFilePath", "QNEWTEMPLATE", "junk", "theme"] {
        assert!(ignored.contains(&name), "{name} is reported: {ignored:?}");
    }
    assert!(!a.profile_json().contains("xxxx"), "what is no setting is not kept");
    a.run("options.profile", json!({"action": "set", "name": "Theirs"})).unwrap();
    assert_eq!(a.session.settings.pickbox, 8.0);
    let now = a.run("options", json!({})).unwrap();
    assert!(now["SAVEFILEPATH"] != folder && now["QNEWTEMPLATE"] == "", "the file chooses no folder of this computer");

    // Nor does a file made here name this computer's.
    a.run("options", json!({"QNEWTEMPLATE": "/home/me/mine.dwt"})).unwrap();
    let text = a.run("options.profile", json!({"action": "export"})).unwrap()["text"].to_string();
    assert!(text.contains("PICKBOX") && !text.contains("mine.dwt") && !text.contains("SAVEFILEPATH"), "{text}");
}

/// Automation can rename the profile a question is about: the answer must not go to another one.
#[test]
fn a_question_about_a_profile_that_is_gone_is_dropped() {
    let mut a = app();
    a.run("options.profile", json!({"action": "add", "name": "Night"})).unwrap();
    menus::activate(&mut a, "options");
    a.ui.dialog = Some("options:profiles".into());
    let mut h = harness(a);
    click(&mut h, "Night");
    click(&mut h, "Rename...");
    h.get_by_role_and_label(Role::TextInput, "New name:");
    h.state_mut().run("options.profile", json!({"action": "rename", "name": "Night", "newName": "Evening"})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("New name:").is_none());
    assert_eq!(h.state().profiles.names(), [FIRST, "Evening"]);
}

#[test]
fn the_profiles_tab_drives_every_action() {
    let dir = temp_dir("options_profiles_tab");
    let (out, back) = (dir.join("dialog.json"), dir.join("dialog.json"));
    let services = Services {
        pick_save_file: Some(Box::new(move |name: &str, _: &str, exts: &[&str]| {
            assert!(name.ends_with(" profile.json") && exts == ["json"]);
            Some(out.to_string_lossy().to_string())
        })),
        pick_file: Some(Box::new(move |_: &str, _: &[&str]| Some(back.to_string_lossy().to_string()))),
        ..Services::default()
    };
    let mut a = CadApp::new(Session::new(), services);
    a.run("options", json!({"PICKBOX": 7})).unwrap();
    menus::activate(&mut a, "options");
    a.ui.dialog = Some("options:profiles".into());
    let mut h = harness(a);
    h.get_by_label("Current profile:");

    // The name is asked for; Esc takes the question away and gives the keyboard back.
    click(&mut h, "Save as New Profile...");
    assert!(h.get_by_role_and_label(Role::TextInput, "New profile name:").accesskit_node().is_focused());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("New profile name:").is_none() && h.state().ui.dialog.is_some(), "only the question closes");
    assert!(h.get_by_label("Save as New Profile...").accesskit_node().is_focused());
    click(&mut h, "Save as New Profile...");
    type_name(&mut h, "New profile name:", "default");
    h.get_by_label("There is already a profile named \"Default\".");
    type_name(&mut h, "New profile name:", "Night");
    assert!(h.state().profiles.names().contains(&"Night".to_string()), "{:?}", h.state().profiles.names());
    // The new profile stays selected: Set Current makes it current.
    click(&mut h, "Set Current");
    assert_eq!(h.state().profiles.current, "Night");
    assert_eq!(h.state().session.settings.pickbox, 7.0);
    shot(&mut h, "options-profiles.png");

    // Rename... the selected profile.
    click(&mut h, "Rename...");
    type_name(&mut h, "New name:", "Evening");
    assert_eq!(h.state().profiles.current, "Evening");

    // Export... and Import... through the host's pickers.
    click(&mut h, "Export...");
    assert!(dir.join("dialog.json").is_file());
    click(&mut h, "Import...");
    assert!(h.state().profiles.names().contains(&"Evening (2)".to_string()), "{:?}", h.state().profiles.names());
    assert_eq!(h.state().profiles.current, "Evening", "importing does not switch to the profile");
    let done = h.get_by_label("Imported as \"Evening (2)\"");
    assert_ne!(done.accesskit_node().live(), egui::accesskit::Live::Off, "announced");

    // The imported profile is selected; Delete... asks first, with the keyboard on Cancel.
    click(&mut h, "Delete...");
    assert!(h.get_by_label("Cancel").accesskit_node().is_focused());
    shot(&mut h, "options-profiles-delete.png");
    click(&mut h, "Delete Profile");
    assert!(!h.state().profiles.names().contains(&"Evening (2)".to_string()));
    assert!(h.get_by_label("Delete...").accesskit_node().is_disabled(), "the current profile is selected again");

    // Back to the first profile.
    click(&mut h, FIRST);
    click(&mut h, "Set Current");
    assert_eq!(h.state().profiles.current, FIRST);
    let unnamed = h.unnamed_widgets();
    assert!(unnamed.is_empty(), "unnamed controls: {unnamed:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
