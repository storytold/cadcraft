//! Layout-changing commands are refused while the Block Editor edits a block definition (where
//! BCLOSE puts the host's layouts back), while harmless queries, model-space viewport splits,
//! Model's plot style table, and `BEDIT <Current Drawing>` keep working.

use cadcraft_engine::blockedit::CURRENT_DRAWING;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

const REFUSAL: &str = "Not available in the Block Editor (editing \"Door\"); close it first (BCLOSE).";

fn setup() -> (Session, Handle) {
    let mut s = Session::new();
    let l = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
    s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [l] })).unwrap();
    let existing = s
        .doc()
        .unwrap()
        .layout("Layout1")
        .unwrap()
        .entities
        .iter()
        .find(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1))
        .map(|e| e.handle);
    let vp = match existing {
        Some(h) => h,
        None => {
            let r = s.execute("mview", &json!({ "layout": "Layout1" })).unwrap();
            Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap()
        }
    };
    (s, vp)
}

fn viewport_count(s: &Session, layout: &str) -> usize {
    s.doc().unwrap().layout(layout).unwrap().entities.iter().filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1)).count()
}

fn viewport(s: &Session, h: Handle) -> cadcraft_engine::doc::Viewport {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Viewport(v) => v.clone(),
        other => panic!("expected viewport, got {other:?}"),
    }
}

fn assert_refused(res: cadcraft_engine::Result<Value>, label: &str) {
    let err = res.expect_err(&format!("{label}: expected refusal during BEDIT")).to_string();
    assert!(err.contains(REFUSAL), "{label}: expected `{REFUSAL}`, got `{err}`");
}

#[test]
fn bedit_block_definition_refuses_layout_changing_commands() {
    let (mut s, vp) = setup();
    // Save a named viewport configuration before opening BEDIT so vports.named can be tested too.
    s.execute("-vports", &json!({ "option": "2" })).unwrap();
    s.execute("-vports", &json!({ "option": "save", "name": "Two" })).unwrap();
    s.execute("-vports", &json!({ "option": "single" })).unwrap();

    let layouts_before = s.doc().unwrap().layouts.clone();
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    // Whole-command layout editors.
    assert_refused(s.execute("layout.newarea", &json!({ "name": "SheetX" })), "layout.newarea");
    assert_refused(s.execute("layout.setarea", &json!({ "handle": vp.hex(), "center": [50, 50], "height": 20 })), "layout.setarea");
    assert_refused(
        s.execute("vpclip", &json!({ "layout": "Layout1", "handle": vp.hex(), "points": [[10, 10], [80, 10], [80, 60], [10, 60]] })),
        "vpclip",
    );
    assert_refused(s.execute("alignspace", &json!({ "layout": "Layout1", "handle": vp.hex(), "model": [[0, 0]], "paper": [[1, 1]] })), "alignspace");
    assert_refused(s.execute("viewport.set", &json!({ "handle": vp.hex(), "locked": true })), "viewport.set");
    assert_refused(s.execute("vplayer", &json!({ "handle": vp.hex(), "freeze": ["0"] })), "vplayer");
    assert_refused(s.execute("vpsync", &json!({ "layout": "Layout1", "master": vp.hex(), "handles": "all" })), "vpsync");

    // Interactive starts for layout-only commands and -pagesetup.
    for cmd in ["layout.newarea", "alignspace", "vpclip", "vplayer", "vpsync", "-pagesetup"] {
        let err = s.start(cmd).expect_err(&format!("interactive {cmd} must be refused")).to_string();
        assert!(err.contains(REFUSAL), "interactive {cmd}: expected `{REFUSAL}`, got `{err}`");
    }

    // Layout-changing pagesetup / -pagesetup forms (single and multi-layout).
    assert_refused(s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A3" })), "pagesetup single");
    assert_refused(s.execute("pagesetup", &json!({ "layouts": ["Layout1"], "paper": "A3" })), "pagesetup list");
    assert_refused(s.execute("pagesetup", &json!({ "layouts": "all", "paper": "A3" })), "pagesetup all");
    assert_refused(s.execute("-pagesetup", &json!({ "layout": "Layout1", "paper": "A3" })), "-pagesetup single");

    // Layout-changing vports* forms.
    for (cmd, params) in [
        ("vports", json!({ "layout": "Layout1", "count": 2 })),
        ("vports.1", json!({ "layout": "Layout1" })),
        ("vports.2", json!({ "layout": "Layout1" })),
        ("vports.3", json!({ "layout": "Layout1" })),
        ("vports.4", json!({ "layout": "Layout1" })),
        ("-vports", json!({ "option": "2", "layout": "Layout1" })),
        ("vports.named", json!({ "name": "Two", "layout": "Layout1" })),
    ] {
        assert_refused(s.execute(cmd, &params), cmd);
    }

    // -plot page setup saving on a layout is refused at Ask::Save, while answering No still finishes cleanly.
    s.script("-PLOT Y\nLayout1\nCADCraft PDF\nA3\nM L N L 1=1 0,0 Y\n.\nY N N N\ntest.pdf\n").unwrap();
    assert!(s.current_prompt().is_some_and(|p| p.message.contains("Save these changes")), "{:?}", s.current_prompt());
    s.log.clear();
    s.cmdline("Y").unwrap();
    assert!(s.log.iter().any(|l| l.contains(REFUSAL)), "expected refusal in log: {:?}", s.log);
    assert!(s.current_prompt().is_some_and(|p| p.message.contains("Save these changes")), "re-asks after refusal");
    s.cmdline("N").unwrap();
    s.cmdline("N").unwrap();
    assert!(s.current_prompt().is_none(), "finishes cleanly after answering No");

    // Nothing changed on any layout.
    assert_eq!(s.doc().unwrap().layouts, layouts_before);
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert_eq!(s.doc().unwrap().layouts, layouts_before);
}

#[test]
fn bedit_block_definition_keeps_harmless_queries_model_vports_and_model_plot_style() {
    let (mut s, _) = setup();
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    // Read-only queries keep working.
    assert!(s.execute("pagesetup", &json!({})).is_ok());
    assert!(s.execute("pagesetup", &json!({ "layout": "Layout1" })).is_ok());
    assert!(s.execute("-pagesetup", &json!({})).is_ok());
    assert!(s.execute("vports.named", &json!({})).is_ok());

    // Model-space viewport splits keep working (JSON and interactive).
    let r = s.execute("vports.2", &json!({})).unwrap();
    assert_eq!(r["tiles"].as_array().map(Vec::len), Some(2));
    s.execute("vports.1", &json!({})).unwrap();
    s.start("vports").unwrap();
    assert!(s.current_prompt().is_some(), "interactive VPORTS opens model-space prompts");
    s.input(Input::Cancel).unwrap();

    // Model's plotStyleTable survives BCLOSE.
    s.execute("pagesetup", &json!({ "layout": "Model", "plotStyleTable": "monochrome.ctb" })).unwrap();
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert_eq!(s.doc().unwrap().model_page.as_ref().map(|m| m.plot_style_table.as_str()), Some("monochrome.ctb"));
}

#[test]
fn bedit_current_drawing_keeps_layout_commands_working() {
    let (mut s, vp) = setup();
    let vps_before = viewport_count(&s, "Layout1");
    s.execute("bedit", &json!({ "name": CURRENT_DRAWING })).unwrap();

    s.execute("layout.newarea", &json!({ "name": "SheetX" })).unwrap();
    s.execute("layout.setarea", &json!({ "handle": vp.hex(), "center": [50, 50], "height": 20 })).unwrap();
    s.execute("vpclip", &json!({ "layout": "Layout1", "handle": vp.hex(), "points": [[10, 10], [80, 10], [80, 60], [10, 60]] })).unwrap();
    s.execute("viewport.set", &json!({ "handle": vp.hex(), "locked": true })).unwrap();
    s.execute("vplayer", &json!({ "handle": vp.hex(), "freeze": ["0"] })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A3" })).unwrap();
    s.execute("vports.2", &json!({ "layout": "Layout1" })).unwrap();
    // Interactive -pagesetup and -plot saving also work in BEDIT <Current Drawing>.
    s.script("-PLOT Y\nLayout1\nCADCraft PDF\nA4\nM P N L 1=1 0,0 Y\n.\nY N N N\ntest.pdf\nY\nN\n").unwrap();
    assert!(s.current_prompt().is_none());

    s.execute("bclose", &json!({ "save": true })).unwrap();

    assert!(s.doc().unwrap().layout("SheetX").is_some(), "layout.newarea survives BCLOSE");
    let v = viewport(&s, vp);
    assert!(v.clip.is_some(), "vpclip survives BCLOSE");
    assert!(v.locked, "viewport.set survives BCLOSE");
    assert!(v.frozen_layers.iter().any(|l| l == "0"), "vplayer survives BCLOSE");
    assert_eq!(viewport_count(&s, "Layout1"), vps_before + 2, "vports.2 layout viewports survive BCLOSE");
    assert!(!s.doc().unwrap().layout("Layout1").unwrap().page.landscape, "-plot page setup save survives BCLOSE");
}
