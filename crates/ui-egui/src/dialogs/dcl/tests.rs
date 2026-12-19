use std::path::{Path, PathBuf};

use cadcraft_doc::EntityKind;
use cadcraft_engine::Session;
use cadcraft_engine::lisp::{DialogControl, DialogEvent, DialogEventOutcome, DialogPrimitive};
use egui::{Rect, Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

use crate::control::{ControlRequest, Outcome};
use crate::{CadApp, Services};

const DCL: &str = r#"parts : dialog {
  label = "Parts";
  : text { label = "Name"; }
  : column {
    : edit_box { key = "part"; label = "Part"; value = "bolt"; }
    : toggle { key = "stock"; label = "In stock"; value = "0"; }
  }
  : row {
    : button { key = "apply"; label = "Apply"; }
    ok_cancel;
  }
}
early_exit : dialog {
  ok_cancel;
  : edit_box { key = "part"; label = "Part"; value = "bolt"; }
}
two_fields : dialog {
  : edit_box { key = "part"; label = "Part"; value = "bolt"; }
  : edit_box { key = "other"; label = "Other"; value = "nut"; }
  ok_cancel;
}
messages : dialog {
  : text { value = "Opening message"; }
  : text { key = "message"; label = "Working"; }
  : text { label = "Explicitly blank message"; value = ""; }
  : button { key = "apply"; label = "Apply"; }
  : button { key = "clear"; label = "Clear message"; }
  ok_cancel;
}
tall_message : dialog {
  : button { key = "grow"; label = "Grow message"; }
  : text { key = "message"; value = "Short"; }
  ok_cancel;
}
grouped : dialog {
  : button { key = "enable"; label = "Enable group"; }
  : row {
    key = "group";
    label = "Group";
    ok_button;
    : column {
      : edit_box { key = "part"; label = "Part"; value = "bolt"; }
      : text { label = "Inside group"; }
    }
  }
  : text { key = "message"; value = "Notice"; }
  cancel_button;
}
disabled_tiles : dialog {
  label = "Disabled tiles";
  : button { key = "off"; label = "Off"; is_enabled = false; action = "(done_dialog 7)"; }
  : button { key = "on"; label = "On"; action = "(mode_tile \"off\" 0)"; }
  : row {
    key = "group";
    is_enabled = false;
    : button { key = "child"; label = "Child"; action = "(setq child 1)"; }
  }
  : button { key = "open"; label = "Open group"; action = "(mode_tile \"group\" 0)"; }
  ok_cancel;
}
keyless : dialog {
  label = "Keyless tiles";
  : edit_box { label = "Name"; value = "bolt"; }
  : list_box { list = "One\nTwo"; }
  : popup_list { list = "Oak\nPine"; value = "1"; }
  : toggle { label = "In stock"; value = "1"; }
  : button { label = "Apply"; }
  ok_cancel;
}
radios : dialog {
  label = "Radios";
  : boxed_radio_row {
    key = "pace";
    : radio_button { key = "quick"; label = "Quick"; value = "1"; }
    : radio_button { key = "careful"; label = "Careful"; }
  }
  : boxed_column {
    : radio_button { key = "left"; label = "Left"; }
    : radio_button { key = "right"; label = "Right"; }
    : radio_button { label = "Keyless choice"; }
  }
  : boxed_radio_row {
    : radio_button { key = "off"; label = "Off"; is_enabled = false; }
    : radio_button { key = "on"; label = "On"; }
  }
  ok_cancel;
}
buttons : dialog {
  label = "Buttons";
  : image_button { key = "pick"; label = "Pick"; width = 2; height = 2; allow_accept = true; }
  : edit_box { key = "field"; label = "Field"; value = "box"; allow_accept = true; }
  : text { key = "log"; value = ""; }
  : button { key = "lock"; label = "Lock"; action = "(mode_tile \"pick\" 1)"; }
  ok_cancel;
}
edit_accept : dialog {
  label = "Edit accept";
  : edit_box { key = "field"; label = "Field"; value = ""; allow_accept = true; }
  ok_cancel;
}
unlabeled_edit : dialog {
  label = "Unlabeled edit";
  : edit_box { key = "quantity"; value = "1"; }
  ok_only;
}
bare_radio : dialog {
  label = "Bare radio";
  : row {
    : radio_button { key = "bare"; }
  }
  ok_only;
}
edit_plain : dialog {
  label = "Edit plain";
  : edit_box { key = "field"; label = "Field"; value = ""; }
  ok_cancel;
}
wide_form : dialog {
  label = "Wide form";
  : row {
    : boxed_column {
      : text { label = "Left column heading with a long caption"; }
      : button { key = "l1"; label = "Left one"; }
      : image_button { key = "l2"; label = "Left two"; width = 80; height = 2; }
    }
    : boxed_column {
      : text { label = "Right column heading with a long caption"; }
      : image_button { key = "r1"; label = "Right one"; width = 80; height = 2; }
      : image_button { key = "r2"; label = "Right two"; width = 80; height = 2; }
    }
  }
  ok_cancel;
}
tall_form : dialog {
  label = "Tall form";
  : boxed_column {
    : button { key = "t01"; label = "Row 01"; }
    : button { key = "t02"; label = "Row 02"; }
    : button { key = "t03"; label = "Row 03"; }
    : button { key = "t04"; label = "Row 04"; }
    : button { key = "t05"; label = "Row 05"; }
    : button { key = "t06"; label = "Row 06"; }
    : button { key = "t07"; label = "Row 07"; }
    : button { key = "t08"; label = "Row 08"; }
    : button { key = "t09"; label = "Row 09"; }
    : button { key = "t10"; label = "Row 10"; }
    : button { key = "t11"; label = "Row 11"; }
    : button { key = "t12"; label = "Row 12"; }
    : button { key = "t13"; label = "Row 13"; }
    : button { key = "t14"; label = "Row 14"; }
    : button { key = "t15"; label = "Row 15"; }
    : button { key = "t16"; label = "Row 16"; }
    : button { key = "t17"; label = "Row 17"; }
    : button { key = "t18"; label = "Row 18"; }
  }
  ok_cancel;
}
list_no_accept : dialog {
  label = "List no accept";
  : list_box { key = "rows"; list = "Panel\nBeam"; value = "0"; }
  ok_cancel;
}
list_accept : dialog {
  label = "List accept";
  : list_box { key = "rows"; list = "Panel\nBeam"; value = "0"; allow_accept = true; }
  ok_cancel;
}
popup_no_accept : dialog {
  label = "Popup no accept";
  : popup_list { key = "kind"; list = "Oak\nPine"; value = "0"; }
  ok_cancel;
}
popup_accept : dialog {
  label = "Popup accept";
  : popup_list { key = "kind"; list = "Oak\nPine"; value = "0"; allow_accept = true; }
  ok_cancel;
}
focus_buttons : dialog {
  label = "Focus buttons";
  : row {
    : button { key = "first"; label = "First"; }
    : button { key = "second"; label = "Second"; }
  }
  ok_only;
}
ampersands : dialog {
  label = "&Form";
  : button { key = "next"; label = "&Next"; }
  : button { key = "both"; label = "&&Both"; }
  : text { key = "text"; value = "&Text"; }
  : edit_box { key = "field"; label = "&Field"; value = "v"; }
  : toggle { key = "opt"; label = "&Opt"; value = "0"; }
  : radio_button { key = "radio"; label = "&Choice"; }
  : list_box { key = "list"; label = "&List"; list = "A\nB"; }
  ok_only;
}
bare_popup : dialog {
  label = "Bare popup";
  : popup_list { list = "Oak\nPine"; }
  ok_only;
}
lonely : dialog {
  label = "Lonely";
  : button { key = "go"; label = "Go"; }
}
blocked_cancel : dialog {
  label = "Blocked cancel";
  : cancel_button { key = "stop"; label = "Stop"; is_enabled = false; }
  ok_only;
}
rows_accept : dialog {
  label = "Rows";
  : list_box { key = "rows"; list = "Panel\nBeam\nBrace"; allow_accept = true; }
  ok_cancel;
}
"#;

struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let scratch = Self::empty();
        std::fs::write(scratch.path.join("parts.dcl"), DCL).unwrap();
        scratch
    }

    /// A new folder, removed on drop. `create_dir` fails on one that is already there, so the
    /// removal can only reach a folder made here.
    fn empty() -> Self {
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "cadcraft-dcl-native-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0),
            MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self { path }
    }

    fn dcl(&self) -> String {
        self.path.join("parts.dcl").display().to_string().replace('\\', "\\\\").replace('"', "\\\"")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    harness_with_dt(app, 0.25)
}

fn harness_with_dt(app: CadApp, step_dt: f32) -> Harness<'static, CadApp> {
    harness_with_contents(app, step_dt, crate::chrome::file_tabs)
}

fn harness_with_contents(app: CadApp, step_dt: f32, contents: fn(&mut CadApp, &mut egui::Ui)) -> Harness<'static, CadApp> {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(step_dt).build_ui_state(
        move |ui, app: &mut CadApp| {
            // Draw the test's part of the main window. The full dock needs a command board
            // that this craft-libs revision can install only in the real window driver.
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            crate::control::begin_frame(&ctx);
            contents(app, ui);
            super::dcl(app, &ctx);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The floating windows `dialogs::show` draws, for the modal guard they share.
fn harness_dialogs(app: CadApp) -> Harness<'static, CadApp> {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(0.25).build_ui_state(
        move |ui, app: &mut CadApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            crate::control::begin_frame(&ctx);
            crate::dialogs::show(app, &ctx);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// [`harness_dialogs`] without the accessibility check another window fails.
fn harness_dialogs_unchecked(app: CadApp) -> Harness<'static, CadApp> {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(0.25).with_accessibility_check(false).build_ui_state(
        move |ui, app: &mut CadApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            crate::control::begin_frame(&ctx);
            crate::dialogs::show(app, &ctx);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// [`harness_with_contents`] at a chosen window size.
fn harness_sized(app: CadApp, width: f32, height: f32) -> Harness<'static, CadApp> {
    let mut h = Harness::builder().with_size(vec2(width, height)).with_step_dt(0.25).build_ui_state(
        move |ui, app: &mut CadApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            crate::control::begin_frame(&ctx);
            crate::chrome::file_tabs(app, ui);
            super::dcl(app, &ctx);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn start(extra: &str) -> (Scratch, Harness<'static, CadApp>) {
    start_with(Scratch::new(), extra)
}

fn start_with(scratch: Scratch, extra: &str) -> (Scratch, Harness<'static, CadApp>) {
    let app = app_with_dialog(&scratch, extra);
    (scratch, harness(app))
}

fn app_with_dialog(scratch: &Scratch, extra: &str) -> CadApp {
    let mut app = CadApp::new(Session::new(), Services::default());
    let code = format!("(progn (setq id (load_dialog \"{}\")) {extra})", scratch.dcl());
    let err = app.cmdline(&code);
    assert!(err.is_none(), "{err:?}");
    assert!(app.session.dialog_active(), "{code}\n{:?}", app.session.log);
    app
}

fn lisp(app: &CadApp, name: &str) -> String {
    cadcraft_engine::lisp::value::to_text(&app.session.lisp_var(name), true)
}

/// A block reference with one editable attribute, selected.
fn select_an_attributed_reference(app: &mut CadApp) {
    let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
    let tag = app.run("attdef", json!({ "tag": "NO", "default": "1", "at": [0, 1] })).unwrap()["handle"].clone();
    app.run("block", json!({ "name": "Tag", "base": [0, 0], "handles": [line, tag], "keep": "delete" })).unwrap();
    let made = app.run("insert", json!({ "name": "Tag", "at": [100, 0], "attribs": { "NO": "7" } })).unwrap();
    let handle = cadcraft_engine::doc::Handle::parse_hex(made["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![handle]);
}

/// ATTEDIT cancels a waiting command before it opens its window. An open form is not one.
#[test]
fn native_dialog_attedit_leaves_an_open_form() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    select_an_attributed_reference(&mut app);
    let code = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (setq status (start_dialog)))", scratch.dcl());
    assert_eq!(app.cmdline(&code), None);
    assert!(app.session.dialog_active(), "{:?}", app.session.log);
    let result = app.run("attedit", serde_json::Value::Null);
    assert!(app.session.dialog_active(), "the form and its routine are still there: {:?}", app.session.log);
    assert!(result.is_err(), "{result:?}");
}

/// Ctrl-click makes copies in a grip edit. A grip grabbed while a routine was still on its way
/// to its form waits behind it, and the click that answers the callback is not its click.
#[test]
fn native_dialog_ctrl_click_gives_the_callback_a_point_while_a_grip_edit_waits() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    let made = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line = cadcraft_engine::doc::Handle::parse_hex(made["handles"][0].as_str().unwrap()).unwrap();
    let code = format!(
        r#"(progn (setq id (load_dialog "{}")) (repeat 200000 (setq i 1)) (new_dialog "parts" id)
                  (action_tile "apply" "(setq pt (getpoint \"Pick a point: \")) (done_dialog 3)")
                  (setq status (start_dialog)))"#,
        scratch.dcl()
    );
    assert_eq!(app.cmdline(&code), None);
    assert!(app.session.lisp_running() && !app.session.dialog_active(), "the routine is between frames");
    app.session.start_grip_edit(&[(line, 1)]).unwrap();
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    for _ in 0..400 {
        if h.state().session.dialog_active() {
            break;
        }
        h.step();
    }
    h.run_steps(2);
    h.get_by_label("Apply").click();
    h.run_steps(2);
    assert!(h.state().session.prompt_text().contains("Pick a point"), "{:?}", h.state().session.log);
    let before = snapshot(h.state().session.doc().unwrap());

    let rect = h.state().canvas.rect.unwrap();
    let point = rect.left_top() + vec2(rect.width() * 0.25, rect.height() * 0.75);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::CTRL));
    h.event(egui::Event::PointerMoved(point));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::CTRL });
        h.step();
    }
    assert!(snapshot(h.state().session.doc().unwrap()) == before, "the grip edit behind the form got no point");
    let picked = lisp(h.state(), "PT");
    assert!(picked.starts_with('('), "the callback's point is the click, not a grip option: {picked}");
    assert_eq!(lisp(h.state(), "STATUS"), "3");
}

#[test]
fn native_dialog_canvas_click_answers_callback_point_prompt() {
    let scratch = Scratch::new();
    let app = app_with_dialog(
        &scratch,
        r#"(new_dialog "parts" id)
           (action_tile "apply" "(setq pt (getpoint \"Pick a point: \")) (done_dialog 3)")
           (setq status (start_dialog))"#,
    );
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    h.get_by_label("Apply").click();
    h.run_steps(2);
    assert!(h.state().session.prompt_text().contains("Pick a point"));

    let rect = h.state().canvas.rect.unwrap();
    let point = rect.left_top() + vec2(rect.width() * 0.25, rect.height() * 0.75);
    h.event(egui::Event::PointerMoved(point));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    assert_eq!(lisp(h.state(), "STATUS"), "3");
    assert_ne!(lisp(h.state(), "PT"), "nil");
    assert!(!h.state().session.dialog_active());
}

fn element(h: &mut Harness<'static, CadApp>, label: &str, role: &str) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let (req, _) = ControlRequest::new("ui.elements", json!({"label": label, "role": role}));
    match crate::control::handle(h.state_mut(), &ctx, &req) {
        Outcome::Done(value) => value["result"].as_array().and_then(|items| items.first().cloned()).unwrap_or(json!({})),
        Outcome::Screenshot { .. } => json!({}),
    }
}

fn contained(h: &mut Harness<'static, CadApp>, label: &str, role: &str) -> bool {
    let e = element(h, label, role);
    let rect = egui::Rect::from_min_size(
        egui::pos2(e["rect"][0].as_f64().unwrap_or(f64::NAN) as f32, e["rect"][1].as_f64().unwrap_or(f64::NAN) as f32),
        vec2(e["rect"][2].as_f64().unwrap_or(f64::NAN) as f32, e["rect"][3].as_f64().unwrap_or(f64::NAN) as f32),
    );
    h.ctx.content_rect().contains_rect(rect)
}

fn outline(controls: &[DialogControl], out: &mut Vec<String>) {
    for control in controls {
        let key = control.key.as_deref().unwrap_or("");
        out.push(format!("{}:{key}:{}", control.kind, if control.row { "row" } else { "column" }));
        outline(&control.children, out);
    }
}

fn painted(h: &Harness<'static, CadApp>) -> Vec<(String, Rect)> {
    fn walk(shape: &Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Text(text) => {
                let rect = text.visual_bounding_rect().intersect(clip);
                if rect.is_positive() {
                    out.push((text.galley.text().to_string(), rect));
                }
            }
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, clip, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for shape in &h.output().shapes {
        walk(&shape.shape, shape.clip_rect, &mut out);
    }
    out
}

fn at(texts: &[(String, Rect)], label: &str) -> Rect {
    texts.iter().find(|(text, _)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
}

/// The native window follows the prepared order and shows the current values.
#[test]
fn native_dialog_shows_prepared_controls() {
    let (_scratch, mut h) = start("(new_dialog \"parts\" id) (start_dialog)");
    h.get_by_label("In stock");
    h.get_by_label("Name");
    h.get_by_label("Apply");
    h.get_by_label("OK");
    h.get_by_label("Cancel");
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt"));
    let view = h.state().session.dialog_view().expect("the waiting dialog");
    assert_eq!(view.title.as_ref(), "Parts");
    let mut order = Vec::new();
    outline(&view.controls, &mut order);
    assert_eq!(
        order,
        vec![
            "text::column",
            "column::column",
            "edit_box:part:column",
            "toggle:stock:column",
            "row::row",
            "button:apply:column",
            "ok_cancel::row",
            "ok_button:accept:column",
            "cancel_button:cancel:column",
        ]
    );
    let texts = painted(&h);
    let (name, part, stock, apply, ok, cancel) =
        (at(&texts, "Name"), at(&texts, "Part"), at(&texts, "In stock"), at(&texts, "Apply"), at(&texts, "OK"), at(&texts, "Cancel"));
    assert!(name.bottom() <= part.top() + 2.0, "Name is above Part: {name:?} {part:?}");
    assert!(part.bottom() <= stock.top() + 2.0, "the column stacks Part above In stock");
    assert!(stock.bottom() <= apply.top() + 2.0, "the buttons sit under the column");
    assert!((apply.center().y - ok.center().y).abs() < 4.0 && (ok.center().y - cancel.center().y).abs() < 4.0, "Apply, OK and Cancel share a row");
    assert!(apply.right() <= ok.left() + 2.0 && ok.right() <= cancel.left() + 2.0, "Apply, OK, Cancel stay in source order");
    if let Ok(path) = std::env::var("CADCRAFT_DCL_SHOT")
        && let Ok(image) = h.render()
    {
        image.save(Path::new(&path)).unwrap();
    }
}

/// An edit and a toggle reach the action, and Accept builds geometry from those values.
#[test]
fn native_dialog_edits_a_field_toggles_and_accepts() {
    let (scratch, mut h) = start(
        r#"(new_dialog "parts" id)
             (action_tile "part" "(setq saw (strcat $key \"=\" $value))")
             (action_tile "stock" "(setq saw (strcat $key \"=\" $value))")
             (setq st (start_dialog))
             (setq part (get_tile "part"))
             (setq stock (get_tile "stock"))
             (if (= st 1) (progn
                (command "-LAYER" "New" part "Set" part "")
                (command "_.LINE" "0,0" "12,0" "")
                (if (= stock "1") (command "_.CIRCLE" "6,4" "2"))))"#,
    );
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt")).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt")).type_text("Clamp");
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "SAW"), "\"part=Clamp\"");
    h.get(by().role(egui::accesskit::Role::TextInput).value("Clamp"));
    h.get_by_label("In stock").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "SAW"), "\"stock=1\"");
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "1");
    assert_eq!(lisp(h.state(), "PART"), "\"Clamp\"");
    assert_eq!(lisp(h.state(), "STOCK"), "\"1\"");
    let name = "Clamp";
    {
        let doc = h.state().session.doc().unwrap();
        assert!(doc.layers.iter().any(|layer| layer.name == name), "the Clamp layer exists");
        let on_layer: Vec<_> = doc.model.iter().filter(|entity| entity.common.layer == name).collect();
        assert_eq!(on_layer.iter().filter(|entity| matches!(entity.kind, EntityKind::Line(_))).count(), 1);
        assert_eq!(on_layer.iter().filter(|entity| matches!(entity.kind, EntityKind::Circle(_))).count(), 1);
    }
    h.state_mut().session.execute("style", &json!({"name": name, "height": 2.5, "current": true})).unwrap();
    let before = snapshot(h.state().session.doc().unwrap());
    let picture = render(h.state_mut());
    let path = scratch.path.join("parts.dxf");
    let bytes = cadcraft_io::write(h.state().session.doc().unwrap(), "parts.dxf").unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let opened = cadcraft_io::read(&std::fs::read(&path).unwrap(), "parts.dxf").unwrap();
    assert_eq!(snapshot(&opened), before);
    h.state_mut().session.open_drawing(opened, "parts", Some(path.display().to_string()));
    assert_eq!(render(h.state_mut()), picture);
}

fn snapshot(doc: &cadcraft_doc::Drawing) -> String {
    let mut entities = Vec::new();
    for entity in doc.model.iter() {
        let layer = entity.common.layer.clone();
        let body = match &entity.kind {
            EntityKind::Line(line) => format!("line {:.3},{:.3} {:.3},{:.3}", line.a.x, line.a.y, line.b.x, line.b.y),
            EntityKind::Circle(circle) => format!("circle {:.3},{:.3} {:.3}", circle.center.x, circle.center.y, circle.radius),
            other => format!("{other:?}"),
        };
        entities.push(format!("{layer} {body}"));
    }
    entities.sort();
    let mut layers: Vec<_> = doc.layers.iter().map(|layer| layer.name.clone()).collect();
    layers.sort();
    let mut styles: Vec<_> = doc.text_styles.iter().map(|style| format!("{}:{:.3}", style.name, style.height)).collect();
    styles.sort();
    let extents = doc.extents(&cadcraft_doc::Space::Model);
    format!(
        "layers={layers:?}\nstyles={styles:?}\nentities={entities:?}\nextents={:.3},{:.3} {:.3},{:.3}\ncurrent={}/{}",
        extents.min.x,
        extents.min.y,
        extents.max.x,
        extents.max.y,
        doc.header.str("CLAYER", "0"),
        doc.header.str("TEXTSTYLE", "Standard"),
    )
}

fn render(app: &mut CadApp) -> Vec<u8> {
    let ctx = egui::Context::default();
    let (req, _) = ControlRequest::new(
        "ui.render",
        json!({"window": [[-1.0, -1.0], [14.0, 8.0]], "width": 80, "height": 48, "background": "white", "fit": false}),
    );
    let Outcome::Done(value) = crate::control::handle(app, &ctx, &req) else { panic!("render") };
    assert_eq!(value["ok"], true, "{value}");
    cadcraft_engine::cmd::file::base64_decode(value["result"]["pngBase64"].as_str().unwrap_or_default()).unwrap()
}

#[test]
fn native_dialog_cancel_returns_drawing_input() {
    let (_scratch, mut h) = start("(new_dialog \"parts\" id) (setq st (start_dialog))");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(!h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "0");
    assert!(h.state_mut().cmdline("LINE 1,1 2,2 ").is_none());
    let lines = h.state().session.doc().unwrap().model.iter().filter(|entity| matches!(entity.kind, EntityKind::Line(_))).count();
    assert_eq!(lines, 1);
}

#[test]
fn native_dialog_commits_the_edit_before_accept_in_source_order() {
    let (_scratch, mut h) = start("(new_dialog \"early_exit\" id) (mode_tile \"part\" 3) (setq st (start_dialog) text (get_tile \"part\"))");
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt")).type_text("clamp");
    h.run_steps(2);
    h.get(by().role(egui::accesskit::Role::TextInput).value("clamp"));
    h.get_by_label("OK").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "ST"), "1");
    assert_eq!(lisp(h.state(), "TEXT"), "\"clamp\"");
}

#[test]
fn native_dialog_keeps_accept_while_an_edit_callback_yields() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "early_exit" id) (mode_tile "part" 3) (setq calls 0)
               (action_tile "part" "(repeat 200000 (setq i 1)) (setq calls (1+ calls))")
               (setq st (start_dialog) text (get_tile "part"))"#,
    );
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt")).type_text("clamp");
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(16);
    assert_eq!(lisp(h.state(), "CALLS"), "1");
    assert_eq!(lisp(h.state(), "ST"), "1");
    assert_eq!(lisp(h.state(), "TEXT"), "\"clamp\"");
}

#[test]
fn native_dialog_keeps_open_when_the_edit_exceeds_the_total_text_limit() {
    use std::fmt::Write as _;

    use cadcraft_engine::lisp::dcl::{MAX_INPUT_BYTES, MAX_STRING_BYTES};

    let scratch = Scratch::new();
    let count = MAX_INPUT_BYTES / MAX_STRING_BYTES;
    let mut fixture = format!(
        "Filler : spacer {{ value = \"{}\"; }}\n\
         limited : dialog {{ ok_cancel; : button {{ key = \"dismiss\"; label = \"Dismiss\"; is_cancel = true; }} : edit_box {{ key = \"part\"; label = \"Part\"; value = \"bolt\"; }}\n",
        "x".repeat(MAX_STRING_BYTES)
    );
    for index in 1..count {
        writeln!(fixture, ": Filler {{ key = \"k{index:02}\"; }}").unwrap();
    }
    let field_bytes: usize = ["accept", "OK", "cancel", "Cancel", "part", "Part", "bolt", "dismiss", "Dismiss"].iter().map(|text| text.len()).sum();
    // Filler keys are three bytes each.
    let remainder = MAX_INPUT_BYTES - (count - 1) * MAX_STRING_BYTES - count * 3 - field_bytes;
    writeln!(fixture, ": spacer {{ key = \"end\"; value = \"{}\"; }} }}", "x".repeat(remainder)).unwrap();
    std::fs::write(scratch.path.join("parts.dcl"), fixture).unwrap();
    let (_scratch, mut h) =
        start_with(scratch, "(new_dialog \"limited\" id) (mode_tile \"part\" 3) (setq st (start_dialog) text (get_tile \"part\"))");
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt")).type_text("clamp");
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "nil");
    h.get(by().role(egui::accesskit::Role::TextInput).value("clamp"));
    assert_eq!(element(&mut h, "The edit exceeded the dialog text limit.", "label")["visible"], true);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "ST"), "0", "the configured cancel key survives the refused edit");
    assert_eq!(lisp(h.state(), "TEXT"), "\"bolt\"");
}

#[test]
fn native_dialog_rejects_growth_past_the_byte_limit_without_truncating() {
    use cadcraft_engine::lisp::dcl::MAX_STRING_BYTES;
    use cadcraft_engine::lisp::value::Value;

    for initial in ["é".repeat(MAX_STRING_BYTES / 2), "x".repeat(MAX_STRING_BYTES)] {
        let (_scratch, mut h) = start(&format!(
            "(new_dialog \"early_exit\" id) (set_tile \"part\" \"{initial}\") (mode_tile \"part\" 2) \
             (setq st (start_dialog) text (get_tile \"part\"))"
        ));
        h.key_press(egui::Key::Home);
        h.run_steps(1);
        h.get(by().role(egui::accesskit::Role::TextInput).value(initial.as_str())).type_text("X");
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.state().session.dialog_active(), "an edit above the byte limit must keep the dialog open");
        assert_eq!(lisp(h.state(), "ST"), "nil");
        assert_eq!(element(&mut h, "The edit exceeded the dialog text limit.", "label")["visible"], true);
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert_eq!(lisp(h.state(), "ST"), "0");
        assert!(matches!(h.state().session.lisp_var("TEXT"), Value::Str(value) if value.as_ref() == initial.as_str()));
    }
}

#[test]
fn native_dialog_uses_the_last_focus_request_in_lisp_order() {
    let (_scratch, mut h) = start("(new_dialog \"two_fields\" id) (mode_tile \"other\" 3) (mode_tile \"part\" 2) (start_dialog)");
    assert_eq!(element(&mut h, "Part", "textbox")["focused"], true);
    assert_eq!(element(&mut h, "Other", "textbox")["focused"], false);
}

#[test]
fn native_dialog_shows_keyless_and_keyed_text_values() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "messages" id) (setq initial (get_tile "message"))
               (action_tile "apply" "(set_tile \"message\" \"Ready\")")
               (action_tile "clear" "(set_tile \"message\" \"\")")
               (setq status (start_dialog) cleared (get_tile "message"))"#,
    );
    assert_eq!(element(&mut h, "Opening message", "label")["visible"], true);
    assert_eq!(element(&mut h, "Working", "label")["visible"], true);
    assert_eq!(lisp(h.state(), "INITIAL"), "\"\"");
    h.get_by_label("Apply").click();
    h.run_steps(3);
    assert_eq!(element(&mut h, "Ready", "label")["visible"], true);
    h.get_by_label("Clear message").click();
    h.run_steps(3);
    assert_ne!(element(&mut h, "Working", "label")["visible"], true, "clear keeps the message blank");
    assert_ne!(element(&mut h, "Ready", "label")["visible"], true);
    assert_ne!(element(&mut h, "Explicitly blank message", "label")["visible"], true);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "STATUS"), "0");
    assert_eq!(lisp(h.state(), "CLEARED"), "\"\"");
}

#[test]
fn native_dialog_scroll_reaches_both_exit_buttons_after_a_message_grows() {
    for (button, status) in [("OK", "1"), ("Cancel", "0")] {
        let (_scratch, mut h) = start(
            r#"(new_dialog "tall_message" id)
                   (action_tile "grow" "(setq message \"X\") (repeat 99 (setq message (strcat message (chr 10) \"X\"))) (set_tile \"message\" message)")
                   (setq status (start_dialog))"#,
        );
        h.get_by_label("Grow message").click();
        h.run_steps(4);
        assert!(matches!(h.state().session.lisp_var("MESSAGE"), cadcraft_engine::lisp::value::Value::Str(text)
            if text.len() == 199 && text.matches('\n').count() == 99));
        assert_ne!(element(&mut h, button, "button")["visible"], true, "the tall message overflows");

        h.event(egui::Event::PointerMoved(h.ctx.content_rect().center()));
        h.run_steps(1);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -2400.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(12);
        assert_eq!(element(&mut h, button, "button")["visible"], true, "scroll reaches {button}");
        h.get_by_label(button).click();
        h.run_steps(3);
        assert_eq!(lisp(h.state(), "STATUS"), status);
    }
}

#[test]
fn native_dialog_disables_group_descendants_and_keyed_labels() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "grouped" id) (mode_tile "part" 3)
               (action_tile "part" "(mode_tile \"group\" 1) (mode_tile \"message\" 1) (mode_tile \"part\" 1)")
               (action_tile "enable" "(mode_tile \"group\" 0) (mode_tile \"message\" 0)")
               (setq status (start_dialog) result (get_tile "part"))"#,
    );
    let id = h.state().session.dialog_id().unwrap();
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt")).type_text("clamp");
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(h.state().session.dialog_id(), Some(id), "the edit callback disables the group before OK");
    for (label, role) in
        [("OK", "button"), ("Part", "textbox"), ("Part", "label"), ("Group", "label"), ("Inside group", "label"), ("Notice", "label")]
    {
        assert_eq!(element(&mut h, label, role)["enabled"], false, "{label}");
    }
    let late =
        h.state_mut().session.dialog_event(DialogEvent { id, key: "accept", reason: 1, value: None, position: None, image_position: None }).unwrap();
    assert_eq!(late, DialogEventOutcome::Ignored);
    assert_eq!(lisp(h.state(), "STATUS"), "nil");

    h.get_by_label("Enable group").click();
    h.run_steps(3);
    for (label, role) in [("OK", "button"), ("Group", "label"), ("Inside group", "label"), ("Notice", "label")] {
        assert_eq!(element(&mut h, label, role)["enabled"], true, "{label}");
    }
    assert_eq!(element(&mut h, "Part", "textbox")["enabled"], false);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "STATUS"), "1");
    assert_eq!(lisp(h.state(), "RESULT"), "\"clamp\"");
}

#[test]
fn native_dialog_releases_editor_state_when_a_successor_opens() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "early_exit" id) (mode_tile "part" 3) (start_dialog)
               (new_dialog "early_exit" id) (start_dialog)"#,
    );
    let first = super::control_id(h.state().session.dialog_id().unwrap(), "part");
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt")).type_text("clamp");
    h.run_steps(2);
    assert!(egui::TextEdit::load_state(&h.ctx, first).is_some());
    h.get_by_label("OK").click();
    h.run_steps(3);
    let second = super::control_id(h.state().session.dialog_id().unwrap(), "part");
    assert_ne!(first, second);
    assert!(egui::TextEdit::load_state(&h.ctx, first).is_none());
    assert!(egui::TextEdit::load_state(&h.ctx, second).is_some());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(egui::TextEdit::load_state(&h.ctx, second).is_none());
}

#[test]
fn native_dialog_applies_focus_selection_and_disable() {
    let (_scratch, mut h) = start(
        "(new_dialog \"parts\" id) \
         (mode_tile \"part\" 2) (mode_tile \"part\" 3) (mode_tile \"stock\" 4) (mode_tile \"apply\" 1) \
         (setq st (start_dialog))",
    );
    let part = element(&mut h, "Part", "textbox");
    assert_eq!(part["focused"], true, "{part}");
    let id = h.state().session.dialog_id().unwrap();
    let state = egui::TextEdit::load_state(&h.ctx, super::control_id(id, "part")).expect("edit state");
    let range = state.cursor.char_range().expect("selection");
    let ends = [range.primary.index.0, range.secondary.index.0];
    assert!(ends.contains(&0) && ends.contains(&4), "bolt is selected: {ends:?}");
    let stock = element(&mut h, "In stock", "checkbox");
    assert_eq!(stock["selected"], true, "{stock}");
    let apply = element(&mut h, "Apply", "button");
    assert_eq!(apply["enabled"], false, "{apply}");
    h.get_by_label("Apply").click();
    h.run_steps(2);
    assert!(h.state().session.dialog_active(), "a disabled button sends no action");
    assert_eq!(lisp(h.state(), "ST"), "nil");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "ST"), "0");
}

#[test]
fn native_dialog_closes_from_an_action_and_ignores_a_late_event() {
    let (scratch, mut h) = start(
        "(new_dialog \"parts\" id) \
         (action_tile \"apply\" \"(setq saw $key) (done_dialog 4) (unload_dialog id)\") \
         (setq st (start_dialog))",
    );
    let first = h.state().session.dialog_id().unwrap();
    h.get_by_label("Apply").click();
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "4");
    assert_eq!(lisp(h.state(), "SAW"), "\"apply\"");
    assert_eq!(lisp(h.state(), "PART"), "nil");
    let again = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (setq st (start_dialog)))", scratch.dcl());
    assert!(h.state_mut().cmdline(&again).is_none());
    h.run_steps(2);
    let second = h.state().session.dialog_id().unwrap();
    assert_ne!(first, second);
    h.state_mut()
        .session
        .dialog_event(DialogEvent { id: first, key: "part", reason: 1, value: Some("stale"), position: None, image_position: None })
        .unwrap();
    h.run_steps(1);
    h.get(by().role(egui::accesskit::Role::TextInput).value("bolt"));
    assert!(h.state().session.dialog_active());
}

#[test]
fn native_dialog_new_tab_closes_and_keeps_the_original_drawing() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.execute("line", &json!({"points": [[0.0, 0.0], [8.0, 0.0]]})).unwrap();
    let code = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (start_dialog))", scratch.dcl());
    assert!(app.cmdline(&code).is_none());
    let mut h = harness(app);
    h.get_by_label("New Drawing").click();
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
    let kept = h.state().session.docs.iter().filter(|doc| doc.doc.model.iter().any(|entity| matches!(entity.kind, EntityKind::Line(_)))).count();
    assert_eq!(kept, 1, "the original drawing keeps its line");
    assert!(h.state_mut().cmdline("(+ 1 2)").is_none());
    assert!(h.state().session.log.iter().any(|line| line.trim() == "3"), "the blank drawing runs Lisp: {:?}", h.state().session.log);
}

const LISTS: &str = r#"catalog : list_box {
  list = "Small\nMedium\nLarge";
  value = "1";
}
wood : popup_list {
  list = "Oak\nPine";
}
choices : dialog {
  label = "Choices";
  : catalog { key = "sizes"; }
  : wood { key = "finish"; }
  : catalog { key = "local"; list = "Red\n\nBlue"; value = "0"; }
  : list_box { key = "many"; multiple_select = true; list = "One\nTwo\nThree"; }
  : popup_list { key = "plain"; }
  : list_box { key = "locked"; list = "Keep\nDrop"; value = "0"; }
  : button { key = "apply"; label = "Apply"; }
  ok_cancel;
}
"#;

fn tile_value(h: &Harness<'static, CadApp>, key: &str) -> String {
    fn walk(controls: &[DialogControl], key: &str) -> Option<String> {
        for control in controls {
            if control.key.as_deref() == Some(key) {
                return Some(control.value.to_string());
            }
            if let Some(found) = walk(&control.children, key) {
                return Some(found);
            }
        }
        None
    }
    let view = h.state().session.dialog_view().expect("dialog is showing");
    walk(&view.controls, key).unwrap_or_else(|| panic!("missing tile {key}"))
}

fn tile_rows(h: &Harness<'static, CadApp>, key: &str) -> Vec<String> {
    fn walk(controls: &[DialogControl], key: &str) -> Option<Vec<String>> {
        for control in controls {
            if control.key.as_deref() == Some(key) {
                return Some(control.rows.iter().map(|row| row.to_string()).collect());
            }
            if let Some(found) = walk(&control.children, key) {
                return Some(found);
            }
        }
        None
    }
    let view = h.state().session.dialog_view().expect("dialog is showing");
    walk(&view.controls, key).unwrap_or_else(|| panic!("missing tile {key}"))
}

fn open_lists(source: &str, extra: &str) -> (Scratch, Harness<'static, CadApp>) {
    open_lists_paced(source, extra, 0.25)
}

/// A short frame keeps two clicks inside the double-click interval. Each click is several frames.
fn open_lists_paced(source: &str, extra: &str, step_dt: f32) -> (Scratch, Harness<'static, CadApp>) {
    let scratch = Scratch::new();
    std::fs::write(scratch.path.join("parts.dcl"), source).unwrap();
    let mut app = CadApp::new(Session::new(), Services::default());
    let code = format!("(progn (setq id (load_dialog \"{}\")) {extra})", scratch.dcl());
    let err = app.cmdline(&code);
    assert!(err.is_none(), "{err:?}");
    assert!(app.session.dialog_active(), "{code}\n{:?}", app.session.log);
    (scratch, harness_with_dt(app, step_dt))
}

#[test]
fn native_dialog_list_double_click_commits_when_its_row_survives() {
    let source = r#"choices : dialog {
            : list_box { key = "rows"; list = "Panel\nBeam\nBrace\nPost\nRail\nCap\nStud\nJoist"; }
            ok_cancel;
        }"#;
    let (_scratch, mut h) = open_lists_paced(
        source,
        r#"(new_dialog "choices" id)
               (action_tile "rows" "(setq reasons (cons $reason reasons))
                 (if (= $reason 1)
                   (progn (start_list \"rows\" 2) (add_list \"Extra\") (end_list))
                   (done_dialog 7))")
               (setq status (start_dialog)) (setq choice (get_tile "rows"))"#,
        0.05,
    );
    h.get_by_label("Panel").click();
    h.get_by_label("Panel").click();
    h.run_steps(5);
    assert_eq!(lisp(h.state(), "STATUS"), "7");
    assert_eq!(lisp(h.state(), "CHOICE"), "\"0\"");
    let reasons = lisp(h.state(), "REASONS");
    assert!(reasons.starts_with("(4 1"), "{reasons}");
}

#[test]
fn native_dialog_list_double_click_drops_a_replaced_row() {
    let source = r#"choices : dialog {
            : list_box { key = "rows"; list = "Panel\nBeam"; }
            ok_cancel;
        }"#;
    let (_scratch, mut h) = open_lists_paced(
        source,
        r#"(new_dialog "choices" id)
               (action_tile "rows" "(setq reasons (cons $reason reasons))
                 (if (= $reason 1)
                   (progn (start_list \"rows\" 1 0) (add_list \"Panel\") (end_list))
                   (done_dialog 7))")
               (setq status (start_dialog))"#,
        0.05,
    );
    h.get_by_label("Panel").click();
    h.get_by_label("Panel").click();
    h.run_steps(5);
    let reasons = lisp(h.state(), "REASONS");
    assert!(reasons.starts_with("(1") && !reasons.contains('4'), "{reasons}");
    assert!(h.state().session.dialog_active());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "STATUS"), "0");
}

#[test]
fn native_dialog_list_double_click_cannot_cross_a_first_click_replacement() {
    let source = r#"choices : dialog {
            : list_box { key = "rows"; list = "Panel\nBeam"; }
            ok_cancel;
        }"#;
    let (_scratch, mut h) = open_lists_paced(
        source,
        r#"(new_dialog "choices" id)
               (setq changed nil)
               (action_tile "rows" "(setq reasons (cons $reason reasons))
                 (if (= $reason 1)
                   (if (not changed)
                     (progn (setq changed T) (start_list \"rows\" 1 0) (add_list \"Panel\") (end_list)))
                   (done_dialog 7))")
               (setq status (start_dialog))"#,
        0.05,
    );
    h.get_by_label("Panel").click();
    h.run_steps(1);
    assert_eq!(lisp(h.state(), "CHANGED"), "T");
    assert_eq!(lisp(h.state(), "REASONS"), "(1)");
    h.get_by_label("Panel").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "REASONS"), "(1 1)");
    assert_eq!(tile_value(&h, "rows"), "0");
    assert!(h.state().session.dialog_active());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "STATUS"), "0");
}

#[test]
fn native_dialog_list_double_click_cannot_pair_with_a_batched_right_click() {
    let source = r#"choices : dialog {
            : list_box { key = "rows"; list = "Panel\nBeam"; }
            ok_cancel;
        }"#;
    let (_scratch, mut h) = open_lists_paced(
        source,
        r#"(new_dialog "choices" id)
               (action_tile "rows" "(setq reasons (cons $reason reasons))
                 (if (= $reason 4) (done_dialog 7))")
               (setq status (start_dialog))"#,
        0.05,
    );
    h.get_by_label("Panel").click();
    h.run_steps(10);
    assert_eq!(lisp(h.state(), "REASONS"), "(1)");
    let position = h.get_by_label("Panel").rect().center();
    // Feed both releases in one frame. Node::click delivers each event in its own frame.
    for button in [egui::PointerButton::Secondary, egui::PointerButton::Primary] {
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::PointerButton { pos: position, button, pressed, modifiers: egui::Modifiers::NONE });
        }
    }
    h.step();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "REASONS"), "(1 1)");
    assert!(h.state().session.dialog_active());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "STATUS"), "0");
}

fn scroll_past_multiline_row(kind: &str, role: &str) {
    let source = format!(
        r#"choices : dialog {{
            : {kind} {{ key = "rows"; value = "1"; }}
            ok_cancel;
        }}"#
    );
    let (_scratch, mut h) = open_lists(
        &source,
        r#"(new_dialog "choices" id)
               (start_list "rows")
               (add_list "Tall\nSecond line\nThird line\nFourth line\nFifth line")
               (setq n 0)
               (repeat 24 (setq n (1+ n)) (add_list (strcat "Row " (itoa n))))
               (end_list)
               (action_tile "rows" "(setq picked $value)")
               (setq status (start_dialog))"#,
    );
    if kind == "popup_list" {
        h.get(by().role(egui::accesskit::Role::ComboBox).label("rows").value("Row 1")).click();
        h.run_steps(3);
    }
    let multiline = "Tall\nSecond line\nThird line\nFourth line\nFifth line";
    let tall = element(&mut h, multiline, role);
    let short = element(&mut h, "Row 1", role);
    let tall_height = tall["rect"][3].as_f64().expect("multiline row");
    let short_height = short["rect"][3].as_f64().expect("single line row");
    assert!((tall_height - short_height).abs() < 0.5, "row heights {tall_height} and {short_height}");
    let x = short["rect"][0].as_f64().unwrap() as f32 + 8.0;
    let y = short["rect"][1].as_f64().unwrap() as f32 + 8.0;
    h.hover_at(egui::pos2(x, y));
    // The scroll area must see the pointer over it before the wheel arrives.
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -1000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::default(),
    });
    h.run_steps(6);
    assert_ne!(element(&mut h, multiline, role)["visible"], true);
    h.get_by_label("Row 24").click();
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "PICKED"), "\"24\"");
    assert_eq!(tile_value(&h, "rows"), "24");
    assert_eq!(tile_rows(&h, "rows")[0], multiline);
    if kind == "popup_list" {
        h.get(by().role(egui::accesskit::Role::ComboBox).label("rows").value("Row 24"));
    }
}

#[test]
fn native_dialog_list_scrolls_past_a_multiline_row() {
    scroll_past_multiline_row("list_box", "listbox");
}

#[test]
fn native_dialog_popup_scrolls_past_a_multiline_row() {
    scroll_past_multiline_row("popup_list", "option");
}

#[test]
fn native_dialog_escape_closes_the_dropdown_before_the_form() {
    let (_scratch, mut h) = open_lists(LISTS, r#"(new_dialog "choices" id) (start_dialog)"#);
    h.get(by().role(egui::accesskit::Role::ComboBox).label("finish").value("Oak")).click();
    h.run_steps(3);
    assert_eq!(element(&mut h, "Pine", "option")["visible"], true);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().session.dialog_active());
    assert_ne!(element(&mut h, "Pine", "option")["visible"], true);
    assert_eq!(tile_value(&h, "finish"), "0");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_focuses_the_dropdown_and_the_selected_list_row() {
    let (_scratch, mut h) = open_lists(
        LISTS,
        r#"(new_dialog "choices" id)
           (start_list "sizes")
           (setq n 0)
           (repeat 25 (setq n (1+ n)) (add_list (strcat "Row " (itoa n))))
           (end_list)
           (set_tile "sizes" "24")
           (mode_tile "finish" 2)
           (action_tile "apply" "(progn (setq requested_sizes T) (mode_tile \"sizes\" 2))")
           (start_dialog)"#,
    );
    assert!(h.get(by().role(egui::accesskit::Role::ComboBox).label("finish")).is_focused());
    assert_eq!(tile_value(&h, "sizes"), "24");
    assert_ne!(element(&mut h, "Row 25", "listbox")["visible"], true);
    let session = &mut h.state_mut().session;
    let id = session.dialog_id().unwrap();
    // Use the adapter's tile event to test the callback and focus request independently of
    // the Apply button's position in the larger list fixture.
    session.dialog_event(super::DialogEvent { id, key: "apply", reason: 1, value: None, position: None, image_position: None }).unwrap();
    h.run_steps(4);
    assert_eq!(lisp(h.state(), "REQUESTED_SIZES"), "T");
    assert!(h.get_by_label("Row 25").is_focused());
}

#[test]
fn native_dialog_selected_rows_have_readable_text() {
    use egui::{Color32, Rgba, Theme};

    fn luminance(color: Color32) -> f32 {
        let color = Rgba::from(color);
        0.2126 * color.r() + 0.7152 * color.g() + 0.0722 * color.b()
    }

    let ctx = egui::Context::default();
    for theme in [Theme::Dark, Theme::Light] {
        crate::theme::apply(&ctx, theme, false);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let height = super::list_row_height(ui);
            super::draw_list_row(ui, true, "Selected row", height);
        });
        output.textures_delta.clear();
        let foreground = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                Shape::Text(text) if text.galley.text() == "Selected row" => {
                    let color = text.galley.job.sections.first()?.format.color;
                    Some(text.override_text_color.unwrap_or(if color == Color32::PLACEHOLDER { text.fallback_color } else { color }))
                }
                _ => None,
            })
            .expect("the row paints its label");
        let foreground = luminance(foreground);
        let background = luminance(ctx.style_of(theme).visuals.selection.bg_fill);
        assert!((foreground.max(background) + 0.05) / (foreground.min(background) + 0.05) >= 4.5, "{theme:?}");
    }
    crate::theme::set_active(Theme::Dark);
}

/// Rows stay in order, a click and a popup agree with the tile, and OK draws from the choice.
///
/// The steps stay in one function so the same dialog run covers selection, refresh, and exit.
#[allow(clippy::cognitive_complexity)]
#[test]
fn native_dialog_list_shows_rows_selects_and_accepts() {
    let (scratch, mut h) = open_lists_paced(
        LISTS,
        r#"(new_dialog "choices" id)
             (setq sizes (get_tile "sizes"))
             (setq finish (get_tile "finish"))
             (setq localv (get_tile "local"))
             (setq manyv (get_tile "many"))
             (setq plain (get_tile "plain"))
             (start_list "local" 1 1)
             (setq first (add_list "Mid"))
             (setq second (add_list "No"))
             (end_list)
             (start_list "sizes" 2) (add_list "X") (add_list "Y") (end_list)
             (start_list "plain") (add_list "First") (add_list "Second") (end_list)
             (mode_tile "locked" 1)
             (action_tile "sizes" "(setq reasons (cons $reason reasons)) (setq saw (strcat $key \"=\" $value))")
             (action_tile "finish" "(setq finish_saw (strcat $key \"=\" $value \"/\" (itoa $reason)))")
             (action_tile "many" "(setq many_reasons (cons $reason many_reasons)) (setq many_saw (strcat $key \"=\" $value))")
             (action_tile "locked" "(setq locked_saw T)")
             (action_tile "apply" "(progn (start_list \"sizes\" 2) (add_list \"Fresh\") (end_list))")
             (setq st (start_dialog))
             (setq chosen (get_tile "sizes"))
             (if (= st 1) (progn
                (command "-LAYER" "New" (strcat "L" chosen) "Set" (strcat "L" chosen) "")
                (command "_.LINE" "0,0" "12,0" "")))"#,
        0.05,
    );
    assert_eq!(lisp(h.state(), "SIZES"), "\"1\"");
    assert_eq!(lisp(h.state(), "FINISH"), "\"0\"");
    assert_eq!(lisp(h.state(), "LOCALV"), "\"0\"");
    assert_eq!(lisp(h.state(), "MANYV"), "\"\"");
    assert_eq!(lisp(h.state(), "PLAIN"), "\"0\"");
    assert_eq!(lisp(h.state(), "FIRST"), "\"Mid\"");
    assert_eq!(lisp(h.state(), "SECOND"), "\"No\"");
    let texts = painted(&h);
    assert!(texts.iter().all(|(text, _)| text != "Mid"));
    let (small, medium, large) = (at(&texts, "Small"), at(&texts, "Medium"), at(&texts, "Large"));
    assert!(small.bottom() <= medium.top() + 2.0 && medium.bottom() <= large.top() + 2.0, "list rows stay in order");
    let same_column = |rect: &egui::Rect, above: egui::Rect| (rect.left() - above.left()).abs() < 40.0 && rect.top() >= above.bottom() - 2.0;
    let extra = texts.iter().find(|(text, rect)| text == "X" && same_column(rect, large)).unwrap_or_else(|| panic!("missing X below Large")).1;
    let last = texts.iter().find(|(text, rect)| text == "Y" && same_column(rect, extra)).unwrap_or_else(|| panic!("missing Y below X")).1;
    assert!(large.bottom() <= extra.top() + 2.0 && extra.bottom() <= last.top() + 2.0, "appended rows follow the original rows");
    let (red, changed, blue) = (at(&texts, "Red"), at(&texts, "No"), at(&texts, "Blue"));
    assert!(red.bottom() <= changed.top() + 2.0 && changed.bottom() <= blue.top() + 2.0, "a repeated change keeps the same row");
    at(&texts, "Oak");
    at(&texts, "First");
    at(&texts, "One");
    at(&texts, "Keep");
    assert_eq!(tile_value(&h, "sizes"), "1");
    assert_eq!(tile_value(&h, "finish"), "0");
    assert_eq!(tile_value(&h, "plain"), "0");
    assert_eq!(tile_value(&h, "many"), "");

    h.get_by_label("Large").click();
    h.run_steps(8);
    assert_eq!(lisp(h.state(), "SAW"), "\"sizes=2\"");
    assert_eq!(tile_value(&h, "sizes"), "2");
    h.get_by_label("Large").click();
    h.get_by_label("Large").click();
    h.run_steps(4);
    let reasons = lisp(h.state(), "REASONS");
    assert!(reasons.starts_with("(4 "), "a double-click follows the selection: {reasons}");
    assert_eq!(tile_value(&h, "sizes"), "2");

    h.get(by().role(egui::accesskit::Role::ComboBox).label("finish").value("Oak")).click();
    h.run_steps(2);
    h.get_by_label("Pine").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "FINISH_SAW"), "\"finish=1/1\"");
    assert_eq!(tile_value(&h, "finish"), "1");
    h.get(by().role(egui::accesskit::Role::ComboBox).label("finish").value("Pine"));

    h.get_by_label("One").click();
    h.run_steps(2);
    h.get_by_label("Three").click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "MANY_SAW"), "\"many=0 2\"");
    assert_eq!(tile_value(&h, "many"), "0 2");
    h.get_by_label("One").click();
    h.run_steps(1);
    h.get_by_label("One").click();
    h.run_steps(2);
    let many_reasons = lisp(h.state(), "MANY_REASONS");
    assert!(!many_reasons.contains('4'), "a multiple list keeps reason 1: {many_reasons}");
    h.get_by_label("Keep").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "LOCKED_SAW"), "nil");
    assert_eq!(tile_value(&h, "locked"), "0");

    h.hover_at(egui::pos2(500.0, 400.0));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -320.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::default(),
    });
    h.run_steps(3);
    h.get_by_label("Apply").click();
    h.run_steps(2);
    assert_eq!(tile_rows(&h, "sizes").last().map(String::as_str), Some("Fresh"));
    h.hover_at(egui::pos2(500.0, 400.0));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -160.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::default(),
    });
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "1");
    assert_eq!(lisp(h.state(), "CHOSEN"), "\"2\"");
    let lines = h.state().session.doc().unwrap().model.iter().filter(|entity| matches!(entity.kind, EntityKind::Line(_))).count();
    assert_eq!(lines, 1);
    assert!(h.state().session.doc().unwrap().layers.iter().any(|layer| layer.name == "L2"));
    let path = scratch.path.join("choices.dxf");
    let bytes = cadcraft_io::write(h.state().session.doc().unwrap(), "choices.dxf").unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let opened = cadcraft_io::read(&std::fs::read(&path).unwrap(), "choices.dxf").unwrap();
    assert!(opened.layers.iter().any(|layer| layer.name == "L2"));
    assert_eq!(opened.model.iter().filter(|entity| matches!(entity.kind, EntityKind::Line(_))).count(), 1);
}

#[test]
fn native_dialog_list_drops_choice_when_edit_rebuilds_rows() {
    let source = r#"changes : dialog {
            : edit_box { key = "edit"; label = "Filter"; value = "A"; }
            : list_box { key = "rows"; list = "Original\nSecond"; }
            ok_cancel;
        }"#;
    let (_scratch, mut h) = open_lists(
        source,
        r#"(new_dialog "changes" id)
               (mode_tile "edit" 3)
               (action_tile "edit" "(start_list \"rows\") (add_list \"Replacement\") (end_list)")
               (action_tile "rows" "(setq picked $value)")
               (setq status (start_dialog))"#,
    );
    assert_eq!(element(&mut h, "Filter", "textbox")["focused"], true);
    h.event(egui::Event::Text("B".into()));
    h.run_steps(2);
    h.get_by_label("Original").click();
    h.run_steps(3);
    assert_eq!(tile_rows(&h, "rows"), ["Replacement"]);
    assert_eq!(tile_value(&h, "rows"), "");
    assert_eq!(lisp(h.state(), "PICKED"), "nil");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "STATUS"), "0");
}

/// Cancel closes the dialog and does not build the drawing.
#[test]
fn native_dialog_list_cancel_keeps_the_drawing() {
    let (_scratch, mut h) = open_lists(
        LISTS,
        r#"(new_dialog "choices" id)
             (start_list "sizes") (add_list "Small") (add_list "Large") (end_list)
             (set_tile "sizes" "1")
             (setq st (start_dialog))
             (if (= st 1) (command "_.LINE" "0,0" "4,0" ""))"#,
    );
    h.get_by_label("Large").click();
    h.run_steps(2);
    assert_eq!(tile_value(&h, "sizes"), "1");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(!h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "0");
    let lines = h.state().session.doc().unwrap().model.iter().filter(|entity| matches!(entity.kind, EntityKind::Line(_))).count();
    assert_eq!(lines, 0);
}

/// A long list leaves the exit button on screen and the first row selectable.
#[test]
fn native_dialog_list_stays_usable_when_the_list_is_long() {
    let mut rows = String::new();
    for index in 0..80 {
        if index > 0 {
            rows.push('\n');
        }
        rows.push_str(&format!("n{index:03}"));
    }
    let source = format!("long : dialog {{\n  label = \"Long\";\n  : list_box {{ key = \"rows\"; list = \"{rows}\"; }}\n  ok_cancel;\n}}\n");
    let (_scratch, mut h) = open_lists(
        &source,
        r#"(new_dialog "long" id) (setq seen (get_tile "rows")) (action_tile "rows" "(setq saw (strcat $key \"=\" $value))") (setq st (start_dialog))"#,
    );
    assert_eq!(lisp(h.state(), "SEEN"), "\"\"");
    let texts = painted(&h);
    at(&texts, "n000");
    at(&texts, "OK");
    assert!(texts.iter().all(|(text, _)| text != "n079"), "the far row stays in the list scroller");
    h.get_by_label("n000").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "SAW"), "\"rows=0\"");
    assert_eq!(tile_value(&h, "rows"), "0");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "ST"), "0");
}

fn quote_lisp(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn slide_word(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn ui_slide(color: u8, x1: u16, y1: u16, x2: u16, y2: u16) -> Vec<u8> {
    let mut out = b"AutoCAD Slide\r\n\x1a\x00".to_vec();
    out.extend_from_slice(&[0x56, 2]);
    slide_word(&mut out, 15);
    slide_word(&mut out, 15);
    out.extend_from_slice(&1_000_000u32.to_le_bytes());
    slide_word(&mut out, 0);
    slide_word(&mut out, 0x1234);
    slide_word(&mut out, 0xff00 | u16::from(color));
    slide_word(&mut out, x1);
    slide_word(&mut out, y1);
    slide_word(&mut out, x2);
    slide_word(&mut out, y2);
    slide_word(&mut out, 0xfc00);
    out
}

fn image_line(h: &Harness<'static, CadApp>) -> (u8, i32, i32, i32, i32) {
    fn find(controls: &[DialogControl]) -> Option<(u8, i32, i32, i32, i32)> {
        for control in controls {
            if control.key.as_deref() == Some("img") {
                let picture = control.image.as_ref()?.picture.as_ref()?;
                return picture.primitives.iter().find_map(|primitive| match primitive {
                    DialogPrimitive::Vector(line) => Some((line.color, line.x1, line.y1, line.x2, line.y2)),
                    DialogPrimitive::Solid(_) => None,
                });
            }
            if let Some(found) = find(&control.children) {
                return Some(found);
            }
        }
        None
    }
    find(&h.state().session.dialog_view().expect("dialog").controls).expect("image line")
}

fn painted_segments(h: &Harness<'static, CadApp>) -> Vec<([egui::Pos2; 2], egui::Color32)> {
    fn walk(shape: &Shape, out: &mut Vec<([egui::Pos2; 2], egui::Color32)>) {
        match shape {
            Shape::LineSegment { points, stroke } => out.push((*points, stroke.color)),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for shape in &h.output().shapes {
        walk(&shape.shape, &mut out);
    }
    out
}

fn line_count(app: &CadApp) -> usize {
    app.session.doc().expect("drawing").model.iter().filter(|entity| matches!(entity.kind, EntityKind::Line(_))).count()
}

#[test]
fn native_dialog_image_uses_canvas_background() {
    use cadcraft_engine::lisp::{DialogImage, DialogPicture, DialogSolid, DialogVector};
    use egui::{Color32, Theme};

    use crate::theme::{self, Canvas, Tokens};

    let control = DialogControl {
        kind: "image".into(),
        key: None,
        label: "".into(),
        value: "".into(),
        rows: Default::default(),
        multiple: false,
        allow_accept: false,
        enabled: true,
        row: false,
        children: Vec::new(),
        image: Some(DialogImage {
            dim_x: 15,
            dim_y: 15,
            picture: Some(
                DialogPicture {
                    primitives: vec![
                        DialogPrimitive::Vector(DialogVector { x1: 1, y1: 2, x2: 12, y2: 2, color: 255 }),
                        DialogPrimitive::Vector(DialogVector { x1: 1, y1: 4, x2: 12, y2: 4, color: 7 }),
                        DialogPrimitive::Solid(DialogSolid { triangles: vec![(2, 6), (8, 6), (8, 12)], color: 255 }),
                    ],
                }
                .into(),
            ),
        }),
    };
    let light_canvas = Color32::from_gray(0xe0);
    let ctx = egui::Context::default();
    for (appearance, model, background, contrast) in [
        (Theme::Dark, None, Tokens::DARK.canvas, Color32::WHITE),
        (Theme::Light, None, Tokens::LIGHT.canvas, Color32::WHITE),
        (Theme::Light, Some(light_canvas), light_canvas, Color32::BLACK),
    ] {
        theme::apply(&ctx, appearance, false);
        theme::set_canvas(Canvas { model, ..Default::default() });
        let mut output = ctx.run_ui(Default::default(), |ui| super::draw_image(ui, &control));
        output.textures_delta.clear();
        assert!(
            output
                .shapes
                .iter()
                .any(|clipped| matches!(&clipped.shape, Shape::Rect(rect) if rect.fill == background && rect.rect.size() == vec2(16.0, 16.0))),
            "image tile uses the canvas background {background:?} in {appearance:?}"
        );
        let lines: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::LineSegment { stroke, .. } => Some(stroke.color),
                _ => None,
            })
            .collect();
        assert_eq!(lines, [Color32::WHITE, contrast]);
        assert!(output.shapes.iter().any(|clipped| matches!(
            &clipped.shape, Shape::Mesh(mesh) if mesh.vertices.len() == 3 && mesh.vertices.iter().all(|vertex| vertex.color == Color32::WHITE)
        )));
    }
    theme::set_canvas(Canvas::default());
    theme::set_active(Theme::Dark);
}

/// The tile shows the placed slide, a button can replace it, and the two exits disagree.
#[test]
fn native_dialog_draws_a_slide_refreshes_it_and_uses_both_exits() {
    let scratch = Scratch::empty();
    let path = &scratch.path;
    std::fs::write(
        path.join("show.dcl"),
        "show : dialog {\n  label = \"Slides\";\n  : image { key = \"img\"; label = \"Slide preview\"; width = 2; height = 1; }\n  : button { key = \"show\"; label = \"Show\"; }\n  ok_cancel;\n}\n",
    )
    .unwrap();
    let red = path.join("red.sld");
    let green = path.join("green.sld");
    std::fs::write(&red, ui_slide(1, 0, 0, 15, 15)).unwrap();
    std::fs::write(&green, ui_slide(3, 0, 15, 15, 0)).unwrap();
    let action = format!("(start_image \"img\") (slide_image 0 0 15 15 {}) (end_image)", quote_lisp(&green.display().to_string()));
    let code = format!(
        "(progn (setq id (load_dialog {})) (new_dialog \"show\" id) (start_image \"img\") (slide_image 0 0 15 15 {}) (end_image) (action_tile \"show\" {}) (setq st (start_dialog)) (if (= st 1) (command \"_.LINE\" \"0,0\" \"4,0\" \"\")))",
        quote_lisp(&path.join("show.dcl").display().to_string()),
        quote_lisp(&red.display().to_string()),
        quote_lisp(&action)
    );
    let mut app = CadApp::new(Session::new(), Services::default());
    let err = app.cmdline(&code);
    assert!(err.is_none(), "{err:?} {:?}", app.session.log);
    let mut h = harness(app);
    assert_eq!(image_line(&h), (1, 0, 15, 15, 0));
    h.get(by().role(egui::accesskit::Role::Image).label("Slide preview"));
    let widget = element(&mut h, "img", "image");
    let left = widget["rect"][0].as_f64().expect("left") as f32;
    let top = widget["rect"][1].as_f64().expect("top") as f32;
    let width = widget["rect"][2].as_f64().expect("width");
    let height = widget["rect"][3].as_f64().expect("height");
    assert!((width - 16.0).abs() < 0.5 && (height - 16.0).abs() < 0.5, "tile is 16 by 16, got {width} by {height}");
    let tile = egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(width as f32, height as f32));
    let red_color = egui::Color32::from_rgb(255, 0, 0);
    let red_line = painted_segments(&h).into_iter().find(|(_, color)| *color == red_color).expect("red segment");
    assert!(tile.contains(red_line.0[0]) && tile.contains(red_line.0[1]), "the slide is clipped to the tile: {:?} vs {tile:?}", red_line.0);
    let near = |point: egui::Pos2, x: f32, y: f32| (point.x - (left + x)).abs() < 1.0 && (point.y - (top + y)).abs() < 1.0;
    assert!(near(red_line.0[0], 0.0, 15.0) && near(red_line.0[1], 15.0, 0.0), "placed segment {:?}", red_line.0);

    h.get_by_label("Show").click();
    h.run_steps(4);
    assert_eq!(image_line(&h), (3, 0, 0, 15, 15));
    let green_color = egui::Color32::from_rgb(0, 255, 0);
    let green_line = painted_segments(&h).into_iter().find(|(_, color)| *color == green_color).expect("green segment");
    assert!(tile.contains(green_line.0[0]) && tile.contains(green_line.0[1]));

    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(lisp(h.state(), "ST"), "1");
    assert_eq!(line_count(h.state()), 1);

    let cancel = "(progn (new_dialog \"show\" id) (setq st (start_dialog)) (if (= st 1) (command \"_.LINE\" \"0,0\" \"8,0\" \"\")))";
    assert!(h.state_mut().cmdline(cancel).is_none(), "{:?}", h.state().session.log);
    h.run_steps(4);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert_eq!(lisp(h.state(), "ST"), "0");
    assert_eq!(line_count(h.state()), 1);
}

#[test]
fn native_dialog_draws_a_tile_with_is_enabled_false_disabled() {
    let (_scratch, mut h) = start(r#"(new_dialog "disabled_tiles" id) (setq status (start_dialog))"#);
    let off = element(&mut h, "Off", "button");
    assert_eq!(off["enabled"], false, "a file-disabled tile starts disabled: {off}");
    let child = element(&mut h, "Child", "button");
    assert_eq!(child["enabled"], false, "a disabled parent disables its children: {child}");
    h.get_by_label("Off").click();
    h.run_steps(2);
    assert!(h.state().session.dialog_active(), "a disabled button runs no action");
    assert_eq!(lisp(h.state(), "STATUS"), "nil");

    h.get_by_label("Open group").click();
    h.run_steps(3);
    assert_eq!(element(&mut h, "Child", "button")["enabled"], true, "mode_tile 0 enables a tile the file disabled");
    h.get_by_label("Child").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "CHILD"), "1");

    h.get_by_label("On").click();
    h.run_steps(3);
    assert_eq!(element(&mut h, "Off", "button")["enabled"], true);
    h.get_by_label("Off").click();
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "STATUS"), "7");
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_disables_drafting_settings_until_it_ends() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("dsettings".into());
    let code = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (setq st (start_dialog)))", scratch.dcl());
    assert!(app.cmdline(&code).is_none());
    assert!(app.session.dialog_active());
    let before = app.session.settings.snapmode;
    let mut h = harness_dialogs(app);

    let snap = h.get_by_label("Snap On (F9)");
    assert!(snap.accesskit_node().is_disabled(), "Drafting Settings is drawn disabled while the form waits");
    snap.click();
    h.run_steps(2);
    assert_eq!(h.state().session.settings.snapmode, before, "the disabled window changes no session setting");

    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
    let snap = h.get_by_label("Snap On (F9)");
    assert!(!snap.accesskit_node().is_disabled(), "the window works again when the form ends");
    snap.click();
    h.run_steps(2);
    assert_ne!(h.state().session.settings.snapmode, before, "the checkbox changes the setting after the form");
}

#[test]
fn native_dialog_keeps_escape_from_closing_text_style() {
    let scratch = Scratch::new();
    let mut app = app_with_dialog(&scratch, r#"(new_dialog "parts" id) (setq st (start_dialog))"#);
    app.ui.dialog = Some("textstyle".into());
    let mut h = harness_dialogs(app);

    assert!(h.get_by_label("New...").accesskit_node().is_disabled());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);

    assert_eq!(lisp(h.state(), "ST"), "0");
    assert!(!h.state().session.dialog_active());
    assert_eq!(h.state().ui.dialog.as_deref(), Some("textstyle"));
    assert!(!h.get_by_label("New...").accesskit_node().is_disabled());
}

#[test]
fn native_dialog_disables_find_until_it_ends() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.execute("text", &json!({ "at": [0.0, 0.0], "text": "needle", "height": 1.0 })).unwrap();
    app.ui.dialog = Some("find".into());
    let mut h = harness_dialogs(app);

    let text_input = egui::accesskit::Role::TextInput;
    h.get_all(by().role(text_input)).next().expect("the find field").click();
    h.run_steps(2);
    h.get_all(by().role(text_input)).next().expect("the find field").type_text("needle");
    h.run_steps(2);
    h.get_by_label("Find All").click();
    h.run_steps(3);
    assert_eq!(h.state().session.selection().len(), 1, "Find All selected its match: {:?}", h.state().session.log);
    // FIND selects its matches; a click on a result row is the change this test watches.
    h.state_mut().session.set_selection(Vec::new());
    h.run_steps(2);
    assert!(h.state().session.selection().is_empty());

    let code = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (setq st (start_dialog)))", scratch.dcl());
    assert!(h.state_mut().cmdline(&code).is_none());
    h.run_steps(3);
    assert!(h.state().session.dialog_active());

    let label = egui::accesskit::Role::Label;
    let row = h.get_all(by().role(label).label_contains("needle")).next().expect("a find result");
    assert!(row.accesskit_node().is_disabled(), "Find is drawn disabled while the form waits");
    row.click();
    h.run_steps(3);
    assert!(h.state().session.selection().is_empty(), "a result click changes nothing during the form");

    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
    let row = h.get_all(by().role(label).label_contains("needle")).next().expect("a find result");
    assert!(!row.accesskit_node().is_disabled(), "the window works again when the form ends");
    row.click();
    h.run_steps(3);
    assert_eq!(h.state().session.selection().len(), 1, "the result click selects after the form");
}

#[test]
fn native_dialog_closes_a_dropdown_another_window_left_open() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("dsettings".into());
    let mut h = harness_dialogs(app);

    let combo = h.get_all(by().role(egui::accesskit::Role::ComboBox)).next().expect("the increment angle drop-down");
    combo.click();
    h.run_steps(2);
    assert!(h.ctx.any_popup_open(), "the drop-down is open");
    let option = h.get_by_label("45").rect().center();
    let before = h.state().session.settings.polarang;

    let code = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (setq st (start_dialog)))", scratch.dcl());
    assert!(h.state_mut().cmdline(&code).is_none());
    h.run_steps(3);
    assert!(h.state().session.dialog_active());
    assert!(!h.ctx.any_popup_open(), "a drop-down from another window does not stay open");

    h.event(egui::Event::PointerMoved(option));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: option, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    assert_eq!(h.state().session.settings.polarang, before, "the closed drop-down writes no setting");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
}

#[test]
fn native_dialog_draws_keyless_tiles_disabled() {
    let (_scratch, mut h) = start(r#"(new_dialog "keyless" id) (setq status (start_dialog))"#);
    for (label, role) in [
        ("Name", "label"),
        ("bolt", "label"),
        ("One", "listbox"),
        ("Two", "listbox"),
        ("Pine", "label"),
        ("In stock", "checkbox"),
        ("Apply", "button"),
    ] {
        let e = element(&mut h, label, role);
        assert_eq!(e["visible"], true, "{label}: {e}");
        assert_eq!(e["enabled"], false, "{label}: {e}");
    }
    h.get_by_label("Apply").click();
    h.run_steps(2);
    assert!(h.state().session.dialog_active(), "an inert button takes no click");
    assert_eq!(lisp(h.state(), "STATUS"), "nil");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "STATUS"), "0");
}

fn radio_checked(h: &mut Harness<'static, CadApp>, label: &str) -> bool {
    h.get(by().role(egui::accesskit::Role::RadioButton).label(label)).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

#[test]
fn native_dialog_radio_groups_change_independently() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "radios" id)
           (action_tile "pace" "(setq picked $value)")
           (setq st (start_dialog))"#,
    );
    assert!(radio_checked(&mut h, "Quick"));
    assert!(!radio_checked(&mut h, "Careful"));
    assert!(!radio_checked(&mut h, "Left"));
    assert_eq!(element(&mut h, "Keyless choice", "label")["visible"], true);
    assert_eq!(element(&mut h, "Off", "radio")["enabled"], false, "a file-disabled radio is disabled");

    h.get_by_label("Careful").click();
    h.run_steps(3);
    assert!(radio_checked(&mut h, "Careful"));
    assert!(!radio_checked(&mut h, "Quick"));
    assert_eq!(lisp(h.state(), "PICKED"), "\"careful\"");
    assert_eq!(tile_value(&h, "pace"), "careful");
    assert!(!radio_checked(&mut h, "Left"), "the other group keeps its choice");

    h.get_by_label("Right").click();
    h.run_steps(3);
    assert!(radio_checked(&mut h, "Right"));
    assert!(!radio_checked(&mut h, "Left"));
    assert!(radio_checked(&mut h, "Careful"));
    assert_eq!(lisp(h.state(), "PICKED"), "\"careful\"", "a plain column's group has no action");

    h.get_by_label("Left").focus();
    h.run_steps(1);
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(radio_checked(&mut h, "Left"), "Space chooses a focused radio button");
    assert!(!radio_checked(&mut h, "Right"));

    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "ST"), "0");
}

#[test]
fn native_dialog_image_button_click_and_space_report_picture_position() {
    let scratch = Scratch::new();
    let slide = scratch.path.join("pick.sld");
    std::fs::write(&slide, ui_slide(1, 0, 0, 15, 15)).unwrap();
    let action = "(setq seen (strcat (itoa $reason) \":\" (itoa $x) \",\" (itoa $y) \",\" $key))";
    let code = format!(
        "(progn (setq id (load_dialog \"{}\")) (new_dialog \"buttons\" id) \
         (start_image \"pick\") (slide_image 0 0 15 15 {}) (end_image) \
         (action_tile \"pick\" {}) (setq st (start_dialog)))",
        scratch.dcl(),
        quote_lisp(&slide.display().to_string()),
        quote_lisp(action)
    );
    let mut app = CadApp::new(Session::new(), Services::default());
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    assert!(app.session.dialog_active(), "an image button starts the form: {:?}", app.session.log);
    let mut h = harness(app);
    h.get(by().role(egui::accesskit::Role::Button).label("Pick"));

    let widget = element(&mut h, "Pick", "button");
    let left = widget["rect"][0].as_f64().expect("left") as f32;
    let top = widget["rect"][1].as_f64().expect("top") as f32;
    let point = egui::pos2(left + 4.5, top + 5.5);
    h.event(egui::Event::PointerMoved(point));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "SEEN"), "\"1:4,5,pick\"");

    h.get(by().role(egui::accesskit::Role::Button).label("Pick")).focus();
    h.run_steps(1);
    let accent = crate::theme::Tokens::get().accent;
    assert!(
        h.output().shapes.iter().any(|shape| matches!(&shape.shape, Shape::Rect(rect) if rect.stroke.color == accent)),
        "the focused image button draws a focus mark"
    );
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "SEEN"), "\"1:7,15,pick\"");

    h.get_by_label("Lock").click();
    h.run_steps(2);
    h.get(by().role(egui::accesskit::Role::Button).label("Pick")).click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "SEEN"), "\"1:7,15,pick\"", "a disabled image button takes no click");

    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "ST"), "0");
}

#[test]
fn native_dialog_enter_presses_the_default_button() {
    let (_scratch, mut h) = start("(new_dialog \"parts\" id) (setq st (start_dialog))");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "1");
}

#[test]
fn native_dialog_enter_presses_a_focused_button_and_escape_cancels() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "parts" id)
           (action_tile "apply" "(setq applied $key)")
           (setq st (start_dialog))"#,
    );
    h.get_by_label("Apply").focus();
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "APPLIED"), "\"apply\"");
    assert!(h.state().session.dialog_active(), "Enter on a focused button runs only its action");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "ST"), "0");
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_allow_accept_commits_then_presses_ok() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "buttons" id)
           (action_tile "field" "(setq field_seen $value)")
           (setq st (start_dialog))"#,
    );
    h.get(by().role(egui::accesskit::Role::TextInput).value("box")).focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get(by().role(egui::accesskit::Role::TextInput).value("box")).type_text("clamp");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "FIELD_SEEN"), "\"clamp\"");
    assert_eq!(lisp(h.state(), "ST"), "1");
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_escape_presses_cancel_or_ok_only() {
    let (_scratch, mut h) = start("(new_dialog \"parts\" id) (setq st (start_dialog))");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "ST"), "0");
    assert!(!h.state().session.dialog_active());

    let (_scratch, mut h) = start("(new_dialog \"bare_popup\" id) (setq st (start_dialog))");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "ST"), "1", "ok_only's OK is the cancel button");
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_keyless_popup_without_a_value_shows_its_first_row_disabled() {
    let (_scratch, mut h) = start(r#"(new_dialog "bare_popup" id) (setq st (start_dialog))"#);
    let oak = element(&mut h, "Oak", "label");
    assert_eq!(oak["visible"], true, "{oak}");
    assert_eq!(oak["enabled"], false, "{oak}");
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "ST"), "1");
}

#[test]
fn native_dialog_image_button_double_click_accepts() {
    let scratch = Scratch::new();
    let slide = scratch.path.join("pick.sld");
    std::fs::write(&slide, ui_slide(1, 0, 0, 15, 15)).unwrap();
    let action = "(setq seen (strcat (itoa $reason) \":\" (itoa $x) \",\" (itoa $y)))";
    let code = format!(
        "(progn (setq id (load_dialog \"{}\")) (new_dialog \"buttons\" id) \
         (start_image \"pick\") (slide_image 0 0 15 15 {}) (end_image) \
         (action_tile \"pick\" {}) (setq st (start_dialog)))",
        scratch.dcl(),
        quote_lisp(&slide.display().to_string()),
        quote_lisp(action)
    );
    let mut app = CadApp::new(Session::new(), Services::default());
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    let mut h = harness_with_dt(app, 0.05);
    h.get(by().role(egui::accesskit::Role::Button).label("Pick")).click();
    h.get(by().role(egui::accesskit::Role::Button).label("Pick")).click();
    h.run_steps(5);
    assert!(lisp(h.state(), "SEEN").starts_with("\"4:"), "{}", lisp(h.state(), "SEEN"));
    assert!(!h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "1", "a double-click on an accepting image button presses OK");
}

#[test]
fn native_dialog_list_double_click_accepts() {
    let (_scratch, mut h) = open_lists_paced(
        "rows_ok : dialog {\n  : list_box { key = \"rows\"; list = \"Panel\\nBeam\"; allow_accept = true; }\n  ok_cancel;\n}\n",
        "(new_dialog \"rows_ok\" id) (action_tile \"rows\" \"(setq seen $reason)\") (setq st (start_dialog))",
        0.05,
    );
    h.get_by_label("Panel").click();
    h.get_by_label("Panel").click();
    h.run_steps(6);
    assert_eq!(lisp(h.state(), "SEEN"), "4");
    assert!(!h.state().session.dialog_active());
    assert_eq!(lisp(h.state(), "ST"), "1", "a double-click on an accepting list presses OK");
}

#[test]
fn native_dialog_escape_still_stops_without_a_usable_cancel() {
    let (_scratch, mut h) = start("(new_dialog \"lonely\" id) (setq st (start_dialog))");
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(h.state().session.dialog_active(), "Enter with no default button does nothing");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
    assert!(!h.state().session.lisp_running());
    assert_eq!(lisp(h.state(), "ST"), "nil");
    assert!(h.state().session.log.iter().any(|line| line.contains("Function cancelled")));
    assert!(h.state_mut().cmdline("(setq after 1)").is_none());

    let (_scratch, mut h) = start("(new_dialog \"blocked_cancel\" id) (setq st (start_dialog))");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().session.dialog_active(), "a disabled Cancel button still lets Escape stop the routine");
    assert!(!h.state().session.lisp_running());
    assert_eq!(lisp(h.state(), "ST"), "nil");
    assert!(h.state().session.log.iter().any(|line| line.contains("Function cancelled")));
    assert!(h.state_mut().cmdline("(setq after 1)").is_none());
}

#[test]
fn native_dialog_enter_commit_that_closes_skips_the_default_button() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "buttons" id)
           (setq n 0)
           (action_tile "field" "(setq n (1+ n)) (done_dialog 5)")
           (setq st (start_dialog))"#,
    );
    h.get(by().role(egui::accesskit::Role::TextInput).value("box")).focus();
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "N"), "1", "the field action runs once");
    assert_eq!(lisp(h.state(), "ST"), "5", "the closing action's status wins over the default button");
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_escape_runs_cancel_from_the_canvas_with_nothing_focused() {
    let scratch = Scratch::new();
    let app = app_with_dialog(
        &scratch,
        r#"(new_dialog "early_exit" id)
           (action_tile "cancel" "(setq cancel_ran 1) (done_dialog 4)")
           (setq st (start_dialog))"#,
    );
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    crate::framework::install_headless(&h.ctx);
    h.run_steps(2);
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.run_steps(1);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "CANCEL_RAN"), "1");
    assert_eq!(lisp(h.state(), "ST"), "4");
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_callback_getstring_still_reads_the_canvas_command_line() {
    let scratch = Scratch::new();
    let app = app_with_dialog(
        &scratch,
        r#"(new_dialog "parts" id)
           (action_tile "apply" "(setq typed (getstring \"Name: \")) (done_dialog 2)")
           (setq st (start_dialog))"#,
    );
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    h.get_by_label("Apply").click();
    h.run_steps(2);
    assert!(h.state().session.prompt_text().contains("Name:"));
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.event(egui::Event::Text("hello".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "TYPED"), "\"hello\"");
    assert_eq!(lisp(h.state(), "ST"), "2");
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_ignores_the_enter_that_opened_it() {
    let scratch = Scratch::new();
    let expression = format!("(progn(setq id(load_dialog\"{}\"))(new_dialog\"early_exit\"id)(setq st(start_dialog)))", scratch.dcl());
    let app = CadApp::new(Session::new(), Services::default());
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    h.event(egui::Event::Text(expression));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(1);
    assert!(h.state().session.dialog_active(), "the Enter that opened the form must not press its OK button");
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(!h.state().session.dialog_active(), "the next Enter presses OK");
    assert_eq!(lisp(h.state(), "ST"), "1");
}

#[test]
fn native_dialog_canvas_escape_closes_the_dropdown_with_nothing_focused() {
    let scratch = Scratch::new();
    std::fs::write(scratch.path.join("parts.dcl"), LISTS).unwrap();
    let mut app = CadApp::new(Session::new(), Services::default());
    let code = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"choices\" id) (start_dialog))", scratch.dcl());
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    assert!(app.session.dialog_active(), "{:?}", app.session.log);
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    crate::framework::install_headless(&h.ctx);
    h.run_steps(2);
    h.get(by().role(egui::accesskit::Role::ComboBox).label("finish").value("Oak")).click();
    h.run_steps(3);
    assert_eq!(element(&mut h, "Pine", "option")["visible"], true);
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.run_steps(1);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().session.dialog_active(), "the drop-down closes before the form");
    assert_ne!(element(&mut h, "Pine", "option")["visible"], true);
    assert_eq!(tile_value(&h, "finish"), "0");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_callback_enter_does_not_press_the_default_button() {
    let scratch = Scratch::new();
    let app = app_with_dialog(
        &scratch,
        r#"(new_dialog "parts" id)
           (action_tile "apply" "(setq typed (getstring \"Name: \"))")
           (setq st (start_dialog))"#,
    );
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    h.get_by_label("Apply").click();
    h.run_steps(2);
    assert!(h.state().session.prompt_text().contains("Name:"));
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.event(egui::Event::Text("hello".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "TYPED"), "\"hello\"");
    assert!(h.state().session.dialog_waiting_for_tile(), "the first Enter returned to the form");
    assert!(h.state().session.dialog_active(), "the Enter that answers the prompt must not press OK");
    assert_eq!(lisp(h.state(), "ST"), "nil");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(!h.state().session.dialog_active(), "a later Enter presses the default button");
    assert_eq!(lisp(h.state(), "ST"), "1");
}

#[test]
fn native_dialog_empty_enter_ending_getpoint_does_not_press_the_default_button() {
    let scratch = Scratch::new();
    let app = app_with_dialog(
        &scratch,
        r#"(new_dialog "parts" id)
           (action_tile "apply" "(setq picked (getpoint \"Pick: \"))")
           (setq st (start_dialog))"#,
    );
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    h.get_by_label("Apply").click();
    h.run_steps(2);
    assert!(h.state().session.prompt_text().contains("Pick:"));
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "PICKED"), "nil");
    assert!(h.state().session.dialog_waiting_for_tile(), "the first Enter returned to the form");
    assert!(h.state().session.dialog_active(), "the Enter that ends the point prompt must not press OK");
    assert_eq!(lisp(h.state(), "ST"), "nil");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(!h.state().session.dialog_active(), "a later Enter presses the default button");
    assert_eq!(lisp(h.state(), "ST"), "1");
}

#[test]
fn native_dialog_enter_in_the_pass_after_a_prompt_appears_only_answers_it() {
    let scratch = Scratch::new();
    let app = app_with_dialog(
        &scratch,
        r#"(new_dialog "parts" id)
           (action_tile "apply" "(setq picked (getpoint \"Pick: \"))")
           (setq st (start_dialog))"#,
    );
    let mut h = harness_with_contents(app, 0.25, crate::canvas::show);
    h.get_by_label("Apply").click();
    // Stop at the first pass that leaves the prompt, so no pass runs between it and the key.
    for _ in 0..8 {
        if h.state().session.prompt_text().contains("Pick:") {
            break;
        }
        h.step();
    }
    assert!(h.state().session.prompt_text().contains("Pick:"));
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(h.state().session.dialog_waiting_for_tile(), "the first Enter returned to the form");
    assert!(h.state().session.dialog_active(), "the Enter that ends the point prompt must not press OK");
    assert_eq!(lisp(h.state(), "ST"), "nil");
}

#[test]
fn native_dialog_edit_enter_commits_its_final_text_once_then_accepts() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    let code = format!(
        "(progn (setq id (load_dialog \"{}\")) (new_dialog \"edit_accept\" id) \
         (setq calls 0 ok_runs 0) \
         (action_tile \"field\" \"(setq calls (1+ calls)) (setq seen (strcat (itoa $reason) \\\":\\\" $value))\") \
         (action_tile \"accept\" \"(setq ok_runs (1+ ok_runs)) (done_dialog 1)\") \
         (setq st (start_dialog)))",
        scratch.dcl()
    );
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    assert!(app.session.dialog_active(), "{:?}", app.session.log);
    let ctx = egui::Context::default();
    let id = app.session.dialog_id().expect("dialog id");
    let frame = |app: &mut CadApp, events: Vec<egui::Event>| {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0))),
            focused: true,
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            crate::control::begin_frame(ui.ctx());
            super::dcl(app, ui.ctx());
        });
        out.textures_delta.clear();
    };
    frame(&mut app, Vec::new());
    ctx.memory_mut(|memory| memory.request_focus(super::control_id(id, "field")));
    frame(&mut app, Vec::new());
    frame(&mut app, vec![egui::Event::Text("cl".into())]);
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    // The rest of the text and the Enter are read in this one pass.
    frame(&mut app, vec![egui::Event::Text("amp".into()), enter(true), enter(false)]);
    assert_eq!(cadcraft_engine::lisp::value::to_text(&app.session.lisp_var("CALLS"), true), "1", "one field callback");
    assert_eq!(cadcraft_engine::lisp::value::to_text(&app.session.lisp_var("SEEN"), true), "\"1:clamp\"", "the final text with reason 1");
    assert_eq!(cadcraft_engine::lisp::value::to_text(&app.session.lisp_var("OK_RUNS"), true), "1");
    assert_eq!(cadcraft_engine::lisp::value::to_text(&app.session.lisp_var("ST"), true), "1");
    assert!(!app.session.dialog_active());
}

#[test]
fn native_dialog_list_double_click_queues_one_default_press() {
    let (_scratch, mut h) = open_lists_paced(
        "rows_ok : dialog {\n  : list_box { key = \"rows\"; list = \"Panel\\nBeam\"; allow_accept = true; }\n  ok_cancel;\n}\n",
        r#"(new_dialog "rows_ok" id)
           (setq picks 0 ok_runs 0)
           (action_tile "rows" "(setq picks (1+ picks))")
           (action_tile "accept" "(setq ok_runs (1+ ok_runs))")
           (setq st (start_dialog))"#,
        0.05,
    );
    h.get_by_label("Panel").click();
    h.get_by_label("Panel").click();
    h.run_steps(6);
    assert_eq!(lisp(h.state(), "OK_RUNS"), "1", "the default button runs once for one double-click");
    assert!(h.state().session.dialog_active());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
}

#[test]
fn native_dialog_list_double_click_dropped_commit_queues_no_default() {
    let (_scratch, mut h) = open_lists_paced(
        "rows_ok : dialog {\n  : list_box { key = \"rows\"; list = \"Panel\\nBeam\"; allow_accept = true; }\n  ok_cancel;\n}\n",
        r#"(new_dialog "rows_ok" id)
           (setq picks 0 ok_runs 0)
           (action_tile "rows" "(setq picks (1+ picks)) (if (= picks 2) (progn (start_list \"rows\" 1 0) (add_list \"Panel\") (end_list)))")
           (action_tile "accept" "(setq ok_runs (1+ ok_runs))")
           (setq st (start_dialog))"#,
        0.05,
    );
    h.get_by_label("Panel").click();
    h.get_by_label("Panel").click();
    h.run_steps(6);
    assert_eq!(lisp(h.state(), "PICKS"), "2", "the second selection reached the row callback");
    assert_eq!(lisp(h.state(), "OK_RUNS"), "0", "a dropped commit presses no default button");
    assert!(h.state().session.dialog_active());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
}

#[test]
fn native_dialog_image_double_click_accept_waits_for_its_prompt() {
    let scratch = Scratch::new();
    let slide = scratch.path.join("pick.sld");
    std::fs::write(&slide, ui_slide(1, 0, 0, 15, 15)).unwrap();
    let code = format!(
        "(progn (setq id (load_dialog \"{}\")) (new_dialog \"buttons\" id) \
         (start_image \"pick\") (slide_image 0 0 15 15 {}) (end_image) \
         (setq ok_runs 0 typed nil) \
         (action_tile \"pick\" \"(if (= $reason 4) (setq typed (getstring \\\"Name: \\\")))\") \
         (action_tile \"accept\" \"(setq ok_runs (1+ ok_runs)) (done_dialog 1)\") \
         (setq st (start_dialog)))",
        scratch.dcl(),
        quote_lisp(&slide.display().to_string())
    );
    let mut app = CadApp::new(Session::new(), Services::default());
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    let mut h = harness_with_contents(app, 0.05, crate::canvas::show);
    h.get(by().role(egui::accesskit::Role::Button).label("Pick")).click();
    h.get(by().role(egui::accesskit::Role::Button).label("Pick")).click();
    h.run_steps(3);
    assert!(h.state().session.prompt_text().contains("Name:"));
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.event(egui::Event::Text("clamp".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "TYPED"), "\"clamp\"");
    assert_eq!(lisp(h.state(), "OK_RUNS"), "1", "the double-click's default press is delivered once");
    assert_eq!(lisp(h.state(), "ST"), "1");
    assert!(!h.state().session.dialog_active());
}

#[test]
fn native_dialog_popup_enter_is_not_read_by_the_shortcuts_window() {
    let scratch = Scratch::new();
    std::fs::write(scratch.path.join("parts.dcl"), LISTS).unwrap();
    let mut app = CadApp::new(Session::new(), Services::default());
    let code = format!(
        "(progn (setq id (load_dialog \"{}\")) (new_dialog \"choices\" id) (action_tile \"finish\" \"(done_dialog 3)\") (setq st (start_dialog)))",
        scratch.dcl()
    );
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    assert!(app.session.dialog_active(), "{:?}", app.session.log);
    let mut h = harness_dialogs_unchecked(app);
    h.get(by().role(egui::accesskit::Role::ComboBox).label("finish").value("Oak")).click();
    h.run_steps(3);
    assert_eq!(element(&mut h, "Pine", "option")["visible"], true);
    h.state_mut().ui.dialog = Some(crate::keys::DIALOG.into());
    h.ctx.data_mut(|m| m.insert_temp(egui::Id::unique("user_keys_recording"), "circle".to_string()));
    h.run_steps(2);
    h.get_by_label("Pine").focus();
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(lisp(h.state(), "ST"), "3");
    assert!(!h.state().session.dialog_active());
    assert!(crate::keys::recording(&h.ctx), "the shortcuts recorder did not take the drop-down's Enter");
    assert!(!h.state().ui.shortcuts.contains_key("circle"));
}

#[test]
fn native_dialog_keyed_radio_without_a_label_has_its_key_as_its_name() {
    let (_scratch, mut h) = start(r#"(new_dialog "bare_radio" id) (setq st (start_dialog))"#);
    h.get(by().role(egui::accesskit::Role::RadioButton).label("bare"));
    h.get_by_label("OK").click();
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "ST"), "1");
}

#[test]
fn native_dialog_unfocused_window_enter_commits_a_plain_field_once() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "edit_plain" id)
           (setq calls 0)
           (action_tile "field" "(setq calls (1+ calls)) (setq seen (strcat (itoa $reason) \":\" $value))")
           (setq st (start_dialog))"#,
    );
    h.get(by().role(egui::accesskit::Role::TextInput).value("")).focus();
    h.run_steps(1);
    h.event(egui::Event::Text("clamp".into()));
    h.run_steps(1);
    h.input_mut().focused = false;
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(h.state().session.dialog_active(), "Enter on a focused edit box without allow_accept must only commit it");
    assert_eq!(lisp(h.state(), "ST"), "nil");
    assert_eq!(lisp(h.state(), "CALLS"), "1");
    assert_eq!(lisp(h.state(), "SEEN"), "\"1:clamp\"");
}

#[test]
fn native_dialog_unfocused_window_space_presses_a_focused_image_button() {
    let scratch = Scratch::new();
    let slide = scratch.path.join("pick.sld");
    std::fs::write(&slide, ui_slide(1, 0, 0, 15, 15)).unwrap();
    let code = format!(
        "(progn (setq id (load_dialog \"{}\")) (new_dialog \"buttons\" id) \
         (start_image \"pick\") (slide_image 0 0 15 15 {}) (end_image) \
         (action_tile \"pick\" \"(setq seen (strcat (itoa $reason) \\\":\\\" $key))\") \
         (setq st (start_dialog)))",
        scratch.dcl(),
        quote_lisp(&slide.display().to_string())
    );
    let mut app = CadApp::new(Session::new(), Services::default());
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    let mut h = harness(app);
    h.get(by().role(egui::accesskit::Role::Button).label("Pick")).focus();
    h.run_steps(1);
    h.input_mut().focused = false;
    h.run_steps(1);
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert_eq!(lisp(h.state(), "SEEN"), "\"1:pick\"");
    assert!(h.state().session.dialog_active());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
}

#[test]
fn native_dialog_wide_form_shows_both_columns_at_the_window_size() {
    let scratch = Scratch::new();
    let app = app_with_dialog(&scratch, r#"(new_dialog "wide_form" id) (setq st (start_dialog))"#);
    let mut h = harness_sized(app, 1440.0, 1000.0);
    for (label, role) in [
        ("Left column heading with a long caption", "label"),
        ("Right column heading with a long caption", "label"),
        ("Left one", "button"),
        ("Left two", "button"),
        ("Right one", "button"),
        ("Right two", "button"),
        ("OK", "button"),
        ("Cancel", "button"),
    ] {
        let e = element(&mut h, label, role);
        assert_eq!(e["visible"], true, "{label}: {e}");
        assert!(contained(&mut h, label, role), "{label} is fully inside the window: {e}");
    }
}

#[test]
fn native_dialog_tall_form_shows_its_last_row_and_buttons() {
    let scratch = Scratch::new();
    let app = app_with_dialog(&scratch, r#"(new_dialog "tall_form" id) (setq st (start_dialog))"#);
    let mut h = harness_sized(app, 1440.0, 1000.0);
    for (label, role) in [("Row 18", "button"), ("OK", "button"), ("Cancel", "button")] {
        let e = element(&mut h, label, role);
        assert_eq!(e["visible"], true, "{label}: {e}");
        assert!(contained(&mut h, label, role), "{label} is fully inside the window: {e}");
    }
}

#[test]
fn native_dialog_form_taller_than_the_window_still_scrolls_to_its_buttons() {
    let scratch = Scratch::new();
    let mut source = String::from("too_tall : dialog {\n  : boxed_column {\n");
    for index in 0..80 {
        source.push_str(&format!("    : button {{ key = \"k{index:02}\"; label = \"Row {index:02}\"; }}\n"));
    }
    source.push_str("  }\n  ok_cancel;\n}\n");
    std::fs::write(scratch.path.join("parts.dcl"), source).unwrap();
    let mut app = CadApp::new(Session::new(), Services::default());
    let code = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"too_tall\" id) (setq st (start_dialog)))", scratch.dcl());
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    let mut h = harness_sized(app, 1440.0, 1000.0);
    assert_ne!(element(&mut h, "OK", "button")["visible"], true, "the form is taller than the window");
    let center = h.ctx.content_rect().center();
    h.event(egui::Event::PointerMoved(center));
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -10000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(8);
    assert_eq!(element(&mut h, "OK", "button")["visible"], true, "scrolling reaches the exit buttons");
    assert!(contained(&mut h, "OK", "button"), "the exit button is fully inside the window");
}

#[test]
fn native_dialog_labels_hide_the_shortcut_marker() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "ampersands" id)
           (setq stored (get_tile "text"))
           (setq st (start_dialog))"#,
    );
    assert_eq!(h.state().session.dialog_view().expect("dialog").title.as_ref(), "Form");
    assert_eq!(lisp(h.state(), "STORED"), "\"&Text\"", "the stored value keeps its marker");
    for (label, role) in
        [("Next", "button"), ("&Both", "button"), ("Text", "label"), ("Field", "label"), ("Opt", "checkbox"), ("Choice", "radio"), ("List", "label")]
    {
        let e = element(&mut h, label, role);
        assert_eq!(e["visible"], true, "{label}: {e}");
    }
    for (label, role) in [
        ("Next", egui::accesskit::Role::Button),
        ("&Both", egui::accesskit::Role::Button),
        ("Field", egui::accesskit::Role::TextInput),
        ("Opt", egui::accesskit::Role::CheckBox),
        ("Choice", egui::accesskit::Role::RadioButton),
    ] {
        h.get(by().role(role).label(label));
    }
}

#[test]
fn native_dialog_enter_on_a_focused_list_row_selects_it_without_accept() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "list_no_accept" id)
           (setq row_runs 0 ok_runs 0)
           (action_tile "rows" "(setq row_runs (1+ row_runs)) (setq seen (strcat (itoa $reason) \":\" $value))")
           (action_tile "accept" "(setq ok_runs (1+ ok_runs))")
           (setq st (start_dialog))"#,
    );
    h.get_by_label("Beam").focus();
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(tile_value(&h, "rows"), "1", "the focused row is selected");
    assert_eq!(lisp(h.state(), "ROW_RUNS"), "1");
    assert_eq!(lisp(h.state(), "SEEN"), "\"1:1\"");
    assert_eq!(lisp(h.state(), "OK_RUNS"), "0", "a list without allow_accept presses no default");
    assert!(h.state().session.dialog_active());
}

#[test]
fn native_dialog_enter_on_a_focused_popup_follows_allow_accept() {
    for (dialog, ok_runs) in [("popup_no_accept", "0"), ("popup_accept", "1")] {
        let (_scratch, mut h) = start(&format!(
            r#"(new_dialog "{dialog}" id)
               (setq ok_runs 0)
               (action_tile "accept" "(setq ok_runs (1+ ok_runs))")
               (setq st (start_dialog))"#
        ));
        h.get(by().role(egui::accesskit::Role::ComboBox).label("kind")).focus();
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(lisp(h.state(), "OK_RUNS"), ok_runs, "{dialog}: only allow_accept lets Enter on a popup press the default");
        assert!(h.state().session.dialog_active(), "{dialog}");
        h.get_by_label("Cancel").click();
        h.run_steps(2);
    }
}

#[test]
fn native_dialog_enter_on_a_focused_list_row_selects_it_then_accepts() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "list_accept" id)
           (setq row_runs 0 ok_runs 0)
           (action_tile "rows" "(setq row_runs (1+ row_runs)) (setq seen (strcat (itoa $reason) \":\" $value))")
           (action_tile "accept" "(setq ok_runs (1+ ok_runs))")
           (setq st (start_dialog))"#,
    );
    h.get_by_label("Beam").focus();
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(tile_value(&h, "rows"), "1");
    assert_eq!(lisp(h.state(), "ROW_RUNS"), "1");
    assert_eq!(lisp(h.state(), "SEEN"), "\"1:1\"");
    assert_eq!(lisp(h.state(), "OK_RUNS"), "1", "allow_accept presses the default once");
    assert!(h.state().session.dialog_active());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
}

#[test]
fn native_dialog_enter_uses_the_button_arrow_focus_moved_to() {
    let (_scratch, mut h) = start(
        r#"(new_dialog "focus_buttons" id)
           (setq first_runs 0 second_runs 0)
           (action_tile "first" "(setq first_runs (1+ first_runs))")
           (action_tile "second" "(setq second_runs (1+ second_runs))")
           (setq st (start_dialog))"#,
    );
    h.get_by_label("First").focus();
    h.run_steps(1);
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    // One raw press per frame: no release frame lets the saved focus catch up with the arrow move.
    h.input_mut().events.push(key(egui::Key::ArrowRight));
    h.step();
    h.input_mut().events.push(key(egui::Key::Enter));
    h.step();
    h.run_steps(1);
    assert_eq!(lisp(h.state(), "SECOND_RUNS"), "1", "Enter presses the button focus moved to");
    assert_eq!(lisp(h.state(), "FIRST_RUNS"), "0");
    assert!(h.state().session.dialog_active());
}

#[test]
fn native_dialog_stays_inside_a_narrow_window() {
    let (scratch, extra) = (Scratch::new(), "(new_dialog \"parts\" id) (setq st (start_dialog))");
    let app = app_with_dialog(&scratch, extra);
    // A 900-point window at the largest interface scale leaves about 300 points.
    let mut h = harness_sized(app, 300.0, 600.0);
    h.run_steps(4);
    let id = h.state().session.dialog_view().expect("dialog").id;
    let window = h.ctx.memory(|memory| memory.area_rect(egui::Id::unique(("cadcraft-dcl-dialog", id)))).expect("form window");
    let screen = h.ctx.content_rect();
    assert!(screen.contains_rect(window), "the form {window:?} stays inside {screen:?}");
}

#[test]
fn native_dialog_owned_escape_is_not_read_by_another_window() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    let code = format!(
        "(progn (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (action_tile \"apply\" \"(setq pt (getpoint \\\"Pick: \\\"))\") (setq st (start_dialog)))",
        scratch.dcl()
    );
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    let id = app.session.dialog_id().expect("dialog id");
    app.session.dialog_event(DialogEvent { id, key: "apply", reason: 1, value: None, position: None, image_position: None }).unwrap();
    assert!(app.session.prompt_text().contains("Pick:"));
    app.ui.dialog = Some("wblock".into());
    let mut h = harness_dialogs_unchecked(app);
    h.run_steps(2);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("wblock"), "WBLOCK is open");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("wblock"), "the DCL-owned Escape did not close WBLOCK");
}

#[test]
fn native_dialog_keyed_edit_without_a_label_is_named_by_its_key() {
    let (_scratch, mut h) = start(r#"(new_dialog "unlabeled_edit" id) (setq st (start_dialog))"#);
    h.get(by().role(egui::accesskit::Role::TextInput).label("quantity"));
    h.get_by_label("OK").click();
    h.run_steps(2);
}

#[test]
fn native_dialog_polar_distance_does_not_clamp_while_disabled() {
    let scratch = Scratch::new();
    let app = app_with_dialog(&scratch, r#"(new_dialog "parts" id) (setq st (start_dialog))"#);
    let mut app = app;
    app.session.settings.polarsnap = true;
    app.session.settings.polardist = 5_000_000.0;
    app.ui.dialog = Some("dsettings".into());
    let mut h = harness_dialogs(app);
    h.run_steps(2);
    assert_eq!(h.state().session.settings.polardist, 5_000_000.0, "drawing a disabled window changes nothing");
}

#[test]
fn drawing_the_options_sliders_changes_no_stored_value() {
    for tab in ["options:display", "options:drafting", "options:selection"] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.settings.cursorsize = 5.4;
        app.session.settings.aperture = 10.4;
        app.session.settings.pickbox = 3.4;
        app.session.settings.gripsize = 5.4;
        app.options.snap_marker_size = 11.4;
        let stored = |app: &CadApp| {
            let s = &app.session.settings;
            (s.cursorsize, s.aperture, s.pickbox, s.gripsize, app.options.snap_marker_size)
        };
        let before = stored(&app);
        app.ui.dialog = Some(tab.into());
        let mut h = harness_dialogs(app);
        h.run_steps(2);
        assert_eq!(stored(h.state()), before, "{tab}");
    }
}

#[test]
fn drawing_the_opacity_slider_changes_no_stored_value() {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.settings.selectionarea = true;
    // A stored value above the slider's range (the setting is a byte, and only the system variable limits it).
    app.session.settings.selectionareaopacity = 150;
    app.ui.dialog = Some("options:selection".into());
    let mut h = harness_dialogs(app);
    h.run_steps(2);
    h.get_by_label("Visual Effect Settings...").click();
    h.run_steps(3);
    h.get(by().role(egui::accesskit::Role::Slider).label("Selection area opacity:"));
    assert_eq!(h.state().session.settings.selectionareaopacity, 150, "drawing the window changes nothing");
    // A form that opens now disables the window; drawing it changes nothing either.
    let code = format!("(progn (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (setq st (start_dialog)))", scratch.dcl());
    assert!(h.state_mut().cmdline(&code).is_none(), "{:?}", h.state().session.log);
    h.run_steps(4);
    assert!(h.state().session.dialog_active());
    let slider = h.get(by().role(egui::accesskit::Role::Slider).label("Selection area opacity:"));
    assert!(slider.accesskit_node().is_disabled(), "the window is drawn disabled while the form waits");
    assert_eq!(h.state().session.settings.selectionareaopacity, 150, "a disabled window changes nothing");
}

#[test]
fn arrow_keys_stay_inside_a_number_box_limit() {
    for (dialog, label, key) in [("dsettings", "Polar distance", egui::Key::ArrowDown), ("options:selection", "Grip size", egui::Key::ArrowUp)] {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.settings.polarsnap = true;
        app.session.settings.polardist = 0.0;
        app.session.settings.gripsize = 20.0;
        app.ui.dialog = Some(dialog.into());
        let mut h = harness_dialogs(app);
        h.get(egui_kittest::kittest::by().role(egui::accesskit::Role::SpinButton).label(label)).focus();
        h.run_steps(2);
        h.key_press(key);
        h.run_steps(2);
        let s = &h.state().session.settings;
        assert!(s.polardist >= 0.0 && s.gripsize <= 20.0, "{dialog}: polar distance {}, grip size {}", s.polardist, s.gripsize);
    }
}

fn prompt_app(action: &str, prompt: &str) -> CadApp {
    prompt_app_after("", action, prompt)
}

/// [`prompt_app`], with the routine running `before` first (`(command "line" "0,0")` leaves LINE
/// running behind the form).
fn prompt_app_after(before: &str, action: &str, prompt: &str) -> CadApp {
    let scratch = Scratch::new();
    let mut app = CadApp::new(Session::new(), Services::default());
    let code = format!(
        "(progn {before} (setq id (load_dialog \"{}\")) (new_dialog \"parts\" id) (action_tile \"apply\" {}) (setq st (start_dialog)))",
        scratch.dcl(),
        quote_lisp(action)
    );
    assert!(app.cmdline(&code).is_none(), "{:?}", app.session.log);
    assert!(app.session.dialog_active());
    let id = app.session.dialog_id().expect("dialog id");
    app.session.dialog_event(DialogEvent { id, key: "apply", reason: 1, value: None, position: None, image_position: None }).unwrap();
    assert!(app.session.prompt_text().contains(prompt), "the callback asks: {:?}", app.session.log);
    app
}

fn canvas_frame(app: &mut CadApp, events: Vec<egui::Event>) {
    let ctx = egui::Context::default();
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        crate::control::begin_frame(ui.ctx());
        crate::canvas::show(app, ui);
        super::dcl(app, ui.ctx());
    });
    out.textures_delta.clear();
}

#[test]
fn native_dialog_prompt_enter_stops_later_command_line_events() {
    let mut app = prompt_app("(setq typed (getstring \"Name: \"))", "Name:");
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    canvas_frame(&mut app, vec![key(egui::Key::Enter), egui::Event::Text("x".into())]);
    assert!(app.session.dialog_waiting_for_tile(), "the callback returned to the form");
    assert_eq!(lisp(&app, "TYPED"), "\"\"", "Enter answered with an empty string");
    assert!(app.cmd.buffer.is_empty(), "the later text did not reach the command line");
}

#[test]
fn native_dialog_prompt_options_pick_stops_later_command_line_events() {
    let mut app = prompt_app("(progn (initget \"Yes No\") (setq picked (getkword \"Pick [Yes/No]: \")))", "Pick");
    app.cmd.options = crate::dyninput::OptionsMenu::open(&["Yes".into(), "No".into()]);
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    canvas_frame(&mut app, vec![enter, egui::Event::Text("x".into())]);
    assert!(app.session.dialog_waiting_for_tile(), "the keyword answer returned to the form");
    assert_eq!(lisp(&app, "PICKED"), "\"Yes\"", "the menu's first option answered");
    assert!(app.cmd.buffer.is_empty(), "the later text did not reach the command line");
}

/// Every item of the menu groups, subitems included, as (id, enabled).
fn menu_items(groups: &[Vec<crate::menus::Entry>]) -> Vec<(String, bool)> {
    fn items(entries: &[crate::menus::Entry], out: &mut Vec<(String, bool)>) {
        for entry in entries {
            match entry {
                crate::menus::Entry::Item { id, enabled, .. } => out.push((id.clone(), *enabled)),
                crate::menus::Entry::Sub { children, .. } => items(children, out),
            }
        }
    }
    let mut out = Vec::new();
    for group in groups {
        items(group, &mut out);
    }
    out
}

/// The ids of every item of the canvas command menu, subitems included.
fn menu_ids(app: &CadApp) -> Vec<String> {
    menu_items(&crate::context_menu::command_entries(app).unwrap_or_default()).into_iter().map(|(id, _)| id).collect()
}

/// A form's callback takes no view command or snap override: ZOOM and PAN are refused during a
/// form, and the menu would type `'zoom.extents` or `_endp` as the callback's answer, clearing the
/// half-typed one first.
#[test]
fn native_dialog_point_menu_offers_no_pan_or_zoom() {
    let app = prompt_app("(setq picked (getpoint \"Corner: \"))", "Corner:");
    let ids = menu_ids(&app);
    assert!(ids.iter().any(|id| id == crate::context_menu::ENTER), "the callback's Enter stays: {ids:?}");
    assert!(!ids.iter().any(|id| id.contains("zoom.") || id.contains("pan.")), "no view command: {ids:?}");
    assert!(!ids.iter().any(|id| id.starts_with(crate::context_menu::SNAP)), "no object snap override: {ids:?}");

    let mut plain = CadApp::new(Session::new(), Services::default());
    plain.session.execute("line", &serde_json::json!({ "points": [[0, 0], [4, 0]] })).unwrap();
    plain.session.start("line").unwrap();
    assert!(menu_ids(&plain).iter().any(|id| id.contains("zoom.extents")), "a LINE prompt still offers them");
}

/// A file picked from the Tools or Insert menu while a callback waits for text must not become its
/// answer: APPLOAD and XATTACH do not start behind the form, so the name is not theirs.
#[test]
fn native_dialog_file_pick_menus_leave_the_callbacks_prompt_alone() {
    for command in ["appload", "xattach"] {
        let mut app = prompt_app("(setq picked (getstring \"Name: \"))", "Name:");
        app.services.pick_lisp = Some(Box::new(|_| Some("/tmp/probe.lsp".into())));
        app.services.pick_open = Some(Box::new(|| Some("/tmp/probe.dwg".into())));
        app.start(command);
        assert_eq!(lisp(&app, "PICKED"), "nil", "{command}: {:?}", app.session.log);
        assert!(app.session.prompt_text().contains("Name:"), "{command}: the callback still asks");
    }
}

/// The Hatch Edit menu action sends HATCHPICK its `Hatch` keyword. With LINE left running behind
/// a form and no HATCHPICK started, that keyword would answer the form's callback.
#[test]
fn native_dialog_hatch_edit_leaves_the_callbacks_prompt_alone() {
    let mut app = prompt_app_after(r#"(command "line" "0,0")"#, "(setq picked (getstring \"Name: \"))", "Name:");
    assert!(app.session.running.is_some(), "LINE waits behind the form");
    crate::hatchdlg::open_edit(&mut app);
    assert_eq!(lisp(&app, "PICKED"), "nil", "{:?}", app.session.log);
    assert!(app.session.prompt_text().contains("Name:"), "the callback still asks");
    assert!(app.hatch_dlg.is_none() && app.ui.dialog.is_none(), "no Hatch window opened");
}

/// The object snap menu (Shift or Ctrl with a right-click) types its items' text. A form's callback
/// would take `_endp` as its answer, and point modifiers do not apply there, so nothing is enabled.
#[test]
fn native_dialog_snap_menu_has_nothing_enabled() {
    let enabled = |app: &CadApp| -> Vec<String> {
        menu_items(&crate::context_menu::snap_entries(app)).into_iter().filter(|(_, on)| *on).map(|(id, _)| id).collect()
    };
    let app = prompt_app("(progn (initget 128) (setq picked (getpoint \"Corner: \")))", "Corner:");
    assert!(enabled(&app).is_empty(), "{:?}", enabled(&app));

    let mut plain = CadApp::new(Session::new(), Services::default());
    plain.session.execute("line", &serde_json::json!({ "points": [[0, 0], [4, 0]] })).unwrap();
    plain.session.start("line").unwrap();
    assert!(enabled(&plain).iter().any(|id| id == "_endp"), "a LINE prompt still offers the snap modes");
}

/// A drawing shortcut cannot start its command while a callback asks for input, so it must not
/// take the half-typed answer either.
#[test]
fn native_dialog_shortcut_keeps_the_callbacks_typed_answer() {
    let mut app = prompt_app("(setq picked (getpoint \"Corner: \"))", "Corner:");
    app.cmd.buffer = "3,4".into();
    crate::menus::activate(&mut app, "circle");
    assert_eq!(app.cmd.buffer, "3,4");
    assert!(app.session.dialog_active() && app.session.running.is_none());
    // A paste held for the clipboard runs by command id, on its own path.
    for id in ["pasteclip", "pasteblock", "pasteorig"] {
        crate::clipboard::run_read(&mut app, id);
        assert_eq!(app.cmd.buffer, "3,4", "{id}");
        assert!(app.session.dialog_active() && app.session.running.is_none(), "{id}");
    }
}
