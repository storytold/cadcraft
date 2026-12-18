//! Integration tests for `.dws` file I/O, `STANDARDS`, `CHECKSTANDARDS`, `LAYTRANS`,
//! undo/redo restoration, and `AutomationRoots` confinement.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::geom::{PolyVertex, Vec2, Vec3};
use cadcraft_doc::{
    Attrib, AttribModes, AttribProps, Block, DashElement, DimKind, DimMarks, DimStyle, Dimension, Drawing, Entity, EntityKind, HAlign, Hatch,
    HatchLoop, Insert, Layer, Line, Linetype, Lineweight, Text, TextStyle, VAlign, Viewport,
};
use cadcraft_engine::Session;
use cadcraft_engine::file_access::{AutomationRoots, confine};
use serde_json::json;

struct TempFolder(PathBuf);

impl std::ops::Deref for TempFolder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_folder(tag: &str) -> TempFolder {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("standards-it").join(format!("{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    TempFolder(dir)
}

fn add_line(d: &mut Drawing, layer: &str) -> cadcraft_doc::Handle {
    let h = d.new_handle();
    let mut e = Entity::new(h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) }));
    e.common.layer = layer.into();
    d.model.push(e);
    h
}

fn init_io() {
    cadcraft_io::dwg_worker::allow_in_process();
    super::refedit_xref::hooks();
}

fn write_drawing(path: &Path, d: &Drawing) {
    init_io();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let bytes = cadcraft_io::write(d, path).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn dws_standards_roundtrips_through_cadcraft_io() {
    let dir = temp_folder("dws-io");
    let mut std_doc = Drawing::new_metric();
    std_doc.linetypes.push(Linetype {
        name: "CENTER2".into(),
        description: "Center (.5x)".into(),
        pattern: vec![DashElement::dash(0.75), DashElement::dash(-0.125)],
    });
    std_doc.layers.push(Layer {
        name: "A-WALL".into(),
        color: Color::Index(1),
        linetype: "CENTER2".into(),
        lineweight: Lineweight::Mm100(35),
        plot: true,
        ..Layer::default()
    });
    std_doc.text_styles.push(TextStyle { name: "NOTES".into(), font: "arial.ttf".into(), height: 2.5, ..TextStyle::default() });
    std_doc.dim_styles.push(DimStyle { name: "ARCH".into(), scale: 50.0, text_style: "NOTES".into(), ..DimStyle::default() });

    let dws_path = dir.join("office.dws");
    write_drawing(&dws_path, &std_doc);

    let raw = std::fs::read(&dws_path).unwrap();
    assert!(raw.starts_with(b"AC10"), ".dws files must be DWG-encoded");
    let reopened = cadcraft_io::read(&raw, &dws_path).unwrap();
    assert_eq!(reopened.layer("A-WALL").unwrap().color, Color::Index(1));
    assert_eq!(reopened.layer("A-WALL").unwrap().lineweight, Lineweight::Mm100(35));
    assert_eq!(reopened.text_style("NOTES").unwrap().height, 2.5);
    assert_eq!(reopened.dim_style("ARCH").unwrap().scale, 50.0);
    assert!(reopened.linetype("CENTER2").is_some());
}

#[test]
fn checkstandards_audits_priority_overrides_and_undoable_fixes() {
    init_io();
    let dir = temp_folder("checkstandards");

    // Primary standard defines A-WALL as red (Index 1) + NOTES height 2.5 + ARCH scale 50.0 + DASH2.
    let mut primary = Drawing::new_metric();
    primary.linetypes.push(Linetype::simple("DASH2", "Standard Dash", &[0.5, -0.25]));
    primary.layers.push(Layer {
        name: "A-WALL".into(),
        color: Color::Index(1),
        linetype: "DASH2".into(),
        lineweight: Lineweight::Mm100(35),
        ..Layer::default()
    });
    primary.text_styles.push(TextStyle { name: "NOTES".into(), font: "arial.ttf".into(), height: 2.5, ..TextStyle::default() });
    primary.dim_styles.push(DimStyle { name: "ARCH".into(), scale: 50.0, text_style: "NOTES".into(), ..DimStyle::default() });
    let primary_path = dir.join("primary.dws");
    write_drawing(&primary_path, &primary);

    // Secondary standard gives conflicting color for A-WALL (Index 3) and adds A-DOOR (Index 4).
    // Priority order must keep Index 1 from `primary`, while still checking A-DOOR from `secondary`.
    let mut secondary = Drawing::new_metric();
    secondary.layers.push(Layer { name: "A-WALL".into(), color: Color::Index(3), ..Layer::default() });
    secondary.layers.push(Layer { name: "A-DOOR".into(), color: Color::Index(4), ..Layer::default() });
    let secondary_path = dir.join("secondary.dws");
    write_drawing(&secondary_path, &secondary);

    let mut s = Session::new();
    {
        let d = s.doc_mut().unwrap();
        d.linetypes.push(Linetype::simple("DASH2", "Wrong desc", &[1.0, -0.5]));
        d.layers.push(Layer { name: "A-WALL".into(), color: Color::Index(5), ..Layer::default() });
        d.layers.push(Layer { name: "A-DOOR".into(), color: Color::Index(4), ..Layer::default() });
        d.layers.push(Layer::new("TEMP_SCRATCH"));
        d.text_styles.push(TextStyle { name: "NOTES".into(), height: 5.0, ..TextStyle::default() });
        d.dim_styles.push(DimStyle { name: "ARCH".into(), scale: 10.0, ..DimStyle::default() });
        let h_wall = add_line(d, "A-WALL");
        let _h_scratch = add_line(d, "TEMP_SCRATCH");
        d.model.modify(h_wall, |e| e.common.color = Color::Index(6));
    }

    // Attach standards (list/add/remove/clear).
    let added =
        s.execute("standards", &json!({ "action": "add", "paths": [primary_path.to_str().unwrap(), secondary_path.to_str().unwrap()] })).unwrap();
    assert_eq!(added["standards"].as_array().unwrap().len(), 2);

    let audit = s.execute("checkstandards", &json!({ "checkByLayer": true })).unwrap();
    let violations = audit["violations"].as_array().unwrap();
    assert!(violations.iter().any(|v| v["id"] == "layer:mismatch:A-WALL"));
    assert!(!violations.iter().any(|v| v["id"] == "layer:mismatch:A-DOOR"), "A-DOOR already matches secondary standard");
    assert!(violations.iter().any(|v| v["id"] == "layer:nonstandard:TEMP_SCRATCH" && v["fixable"] == false));
    assert!(violations.iter().any(|v| v["id"] == "textStyle:mismatch:NOTES"));
    assert!(violations.iter().any(|v| v["id"] == "dimStyle:mismatch:ARCH"));
    assert!(violations.iter().any(|v| v["id"] == "linetype:mismatch:DASH2"));
    let override_id = violations.iter().find(|v| v["kind"] == "entityOverride").unwrap()["id"].as_str().unwrap().to_string();

    // Ignore dimStyle violation and fix only the ByLayer override first.
    let partial =
        s.execute("checkstandards", &json!({ "checkByLayer": true, "fixIds": [override_id], "ignoreIds": ["dimStyle:mismatch:ARCH"] })).unwrap();
    assert_eq!(partial["fixed"].as_array().unwrap().len(), 1);
    assert_eq!(partial["ignored"].as_array().unwrap().len(), 1);
    assert_eq!(s.doc().unwrap().model.iter().next().unwrap().common.color, Color::ByLayer);

    // Fix all remaining fixable symbol mismatches in one undoable step.
    let fixed_all = s.execute("checkstandards", &json!({ "fix": true })).unwrap();
    assert!(fixed_all["fixed"].as_array().unwrap().len() >= 4);
    assert_eq!(s.doc().unwrap().layer("A-WALL").unwrap().color, Color::Index(1), "primary standard color wins");
    assert_eq!(s.doc().unwrap().layer("A-WALL").unwrap().linetype, "DASH2");
    assert_eq!(s.doc().unwrap().text_style("NOTES").unwrap().height, 2.5);
    assert_eq!(s.doc().unwrap().dim_style("ARCH").unwrap().scale, 50.0);
    assert_eq!(s.doc().unwrap().linetype("DASH2").unwrap().description, "Standard Dash");

    // Non-standard TEMP_SCRATCH remains (unfixable).
    assert_eq!(fixed_all["violations"].as_array().unwrap().len(), 1);

    // Undo restores prior symbol values cleanly.
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().layer("A-WALL").unwrap().color, Color::Index(5));

    // Also test DIMSCALE header sync when ARCH is current.
    let mut s_sync = Session::new();
    {
        let d = s_sync.doc_mut().unwrap();
        d.dim_styles.push(DimStyle { name: "ARCH".into(), scale: 10.0, ..DimStyle::default() });
        d.header.set_str("DIMSTYLE", "ARCH");
        d.sync_dim_vars();
    }
    s_sync.execute("checkstandards", &json!({ "standards": primary_path.to_str().unwrap(), "fix": true })).unwrap();
    assert_eq!(s_sync.doc().unwrap().header.f64("DIMSCALE", 1.0), 50.0);

    // Standards remove/clear work cleanly.
    let cleared = s.execute("standards", &json!({ "action": "clear" })).unwrap();
    assert!(cleared["standards"].as_array().unwrap().is_empty());
}

#[test]
fn laytrans_translates_blocks_clayer_viewports_presets_and_undoes() {
    init_io();
    let dir = temp_folder("laytrans");

    let mut std_doc = Drawing::new_metric();
    std_doc.linetypes.push(Linetype::simple("HIDDEN2", "Hidden", &[0.25, -0.125]));
    std_doc.layers.push(Layer {
        name: "A-WALL".into(),
        color: Color::Index(2),
        linetype: "HIDDEN2".into(),
        lineweight: Lineweight::Mm100(50),
        ..Layer::default()
    });
    let std_path = dir.join("company.dws");
    write_drawing(&std_path, &std_doc);

    let mut s = Session::new();
    {
        let d = s.doc_mut().unwrap();
        d.layers.push(Layer::new("OLD_WALL"));
        let h_model = add_line(d, "OLD_WALL");
        d.model.modify(h_model, |e| e.common.color = Color::Index(1));

        let mut blk = Block::new("UNIT_BLK");
        let bh = d.new_handle();
        let mut be = Entity::new(bh, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(2.0, 0.0, 0.0) }));
        be.common.layer = "OLD_WALL".into();
        blk.entities.push(be);
        d.blocks.insert("UNIT_BLK".into(), Arc::new(blk));

        let vh = d.new_handle();
        let vp = Viewport {
            center: Vec3::ZERO,
            width: 10.0,
            height: 10.0,
            view_center: cadcraft_doc::geom::Vec2::ZERO,
            view_height: 10.0,
            id: 2,
            locked: false,
            frozen_layers: vec!["OLD_WALL".into()],
            layer_colors: vec![("OLD_WALL".into(), Color::Index(3))],
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            extra: Vec::new(),
            twist: 0.0,
        };
        let layout = d.layouts.iter_mut().next().unwrap();
        layout.entities.push(Entity::new(vh, EntityKind::Viewport(vp)));
        d.header.set_str("CLAYER", "OLD_WALL");
    }

    let mapping_path = dir.join("office.layers.json");
    let res = s
        .execute(
            "laytrans",
            &json!({
                "standards": std_path.to_str().unwrap(),
                "map": { "OLD_WALL": "A-WALL" },
                "saveMapping": mapping_path.to_str().unwrap(),
                "forceByLayer": true,
                "translateBlocks": true,
                "purge": true
            }),
        )
        .unwrap();

    assert_eq!(res["objectsMoved"], 2);
    assert_eq!(res["blocksUpdated"], 1);
    assert_eq!(res["layersCreated"], 1);
    assert_eq!(res["layersPurged"], 1);
    assert_eq!(res["byLayerReset"], 2);
    assert!(mapping_path.is_file());

    {
        let d = s.doc().unwrap();
        assert!(d.layer("OLD_WALL").is_none(), "source layer purged");
        let target = d.layer("A-WALL").unwrap();
        assert_eq!(target.color, Color::Index(2));
        assert_eq!(target.linetype, "HIDDEN2");
        assert!(d.linetype("HIDDEN2").is_some(), "referenced standard linetype imported");
        assert_eq!(d.header.str("CLAYER", "0"), "A-WALL");
        assert_eq!(d.model.iter().next().unwrap().common.layer, "A-WALL");
        assert_eq!(d.model.iter().next().unwrap().common.color, Color::ByLayer);
        assert_eq!(d.block("UNIT_BLK").unwrap().entities.iter().next().unwrap().common.layer, "A-WALL");
        let vp = match &d.layouts.iter().next().unwrap().entities.iter().next().unwrap().kind {
            EntityKind::Viewport(v) => v,
            _ => panic!("expected viewport"),
        };
        assert_eq!(vp.frozen_layers, vec!["A-WALL".to_string()]);
        assert_eq!(vp.layer_colors[0].0, "A-WALL");
    }

    // Overwrite protection on saveMapping.
    s.execute("undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().layer("OLD_WALL").is_some());
    assert!(
        s.execute("laytrans", &json!({ "mappingFile": mapping_path.to_str().unwrap(), "saveMapping": mapping_path.to_str().unwrap() })).is_err(),
        "saveMapping must refuse overwriting without overwrite: true"
    );
    assert!(
        s.execute(
            "laytrans",
            &json!({ "mappingFile": mapping_path.to_str().unwrap(), "saveMapping": mapping_path.to_str().unwrap(), "overwrite": true })
        )
        .is_ok()
    );
    assert!(s.doc().unwrap().layer("OLD_WALL").is_none());
}

#[test]
fn standards_and_laytrans_enforce_automation_roots_and_protected_layers() {
    init_io();
    let dir = temp_folder("security");
    let in_root = dir.join("allowed_in");
    let out_root = dir.join("allowed_out");
    let outside = dir.join("outside");
    std::fs::create_dir_all(&in_root).unwrap();
    std::fs::create_dir_all(&out_root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let outside_dws = outside.join("secret.dws");
    write_drawing(&outside_dws, &Drawing::new_metric());
    let inside_dws = in_root.join("ok.dws");
    write_drawing(&inside_dws, &Drawing::new_metric());

    let mut s = Session::new();
    {
        let d = s.doc_mut().unwrap();
        d.layers.push(Layer::new("XREF1|WALL"));
    }

    let roots = AutomationRoots::new(Some(&in_root), Some(&out_root)).unwrap();
    confine(roots.as_ref(), || {
        // Cannot attach/checkstandards outside read root.
        assert!(s.execute("standards", &json!({ "action": "add", "path": outside_dws.to_str().unwrap() })).is_err());
        assert!(s.execute("checkstandards", &json!({ "standards": outside_dws.to_str().unwrap() })).is_err());

        // Inside root works; xref layers are skipped from non-standard warnings.
        let audit = s.execute("checkstandards", &json!({ "standards": inside_dws.to_str().unwrap() })).unwrap();
        let names: Vec<&str> = audit["violations"].as_array().unwrap().iter().filter_map(|v| v["name"].as_str()).collect();
        assert!(!names.contains(&"XREF1|WALL"));
        assert!(!names.contains(&"0"));
        assert!(!names.contains(&"Defpoints"));

        // Cannot translate xref layer names or write mapping outside out_root.
        assert!(s.execute("laytrans", &json!({ "map": { "XREF1|WALL": "A-WALL" } })).is_err());
        let blocked_map = outside.join("escape.layers.json");
        assert!(s.execute("laytrans", &json!({ "map": { "0": "A-WALL" }, "saveMapping": blocked_map.to_str().unwrap() })).is_err());
        assert!(!blocked_map.exists());

        // Protected layers 0 and Defpoints are never purged even if listed in map.
        s.execute("laytrans", &json!({ "map": { "0": "A-WALL", "Defpoints": "A-WALL" }, "purge": true })).unwrap();
        assert!(s.doc().unwrap().layer("0").is_some());
        assert!(s.doc().unwrap().layer("Defpoints").is_some());
    });
}

#[test]
fn laytrans_single_pass_chaining_and_skipped_block_purge_safety() {
    init_io();
    let mut s = Session::new();
    {
        let d = s.doc_mut().unwrap();
        d.layers.push(Layer::new("A"));
        d.layers.push(Layer::new("B"));
        d.layers.push(Layer::new("BLK_ONLY"));
        let _ = add_line(d, "A");
        let _ = add_line(d, "B");
        let _ = add_line(d, "BLK_ONLY");

        let mut blk = Block::new("KEEP_BLK");
        let bh = d.new_handle();
        let mut be = Entity::new(bh, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) }));
        be.common.layer = "BLK_ONLY".into();
        blk.entities.push(be);
        d.blocks.insert("KEEP_BLK".into(), Arc::new(blk));

        let vh = d.new_handle();
        let vp = Viewport {
            center: Vec3::ZERO,
            width: 10.0,
            height: 10.0,
            view_center: cadcraft_doc::geom::Vec2::ZERO,
            view_height: 10.0,
            id: 2,
            locked: false,
            frozen_layers: vec!["A".into(), "B".into()],
            layer_colors: Vec::new(),
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            extra: Vec::new(),
            twist: 0.0,
        };
        let layout = d.layouts.iter_mut().next().unwrap();
        layout.entities.push(Entity::new(vh, EntityKind::Viewport(vp)));
    }

    // Chained map A->B, B->C translates viewport frozen list in a single pass ([B, C], not [C, C]),
    // and translateBlocks: false retains BLK_ONLY in d.layers because KEEP_BLK still references it.
    s.execute(
        "laytrans",
        &json!({
            "map": { "A": "B", "B": "C", "BLK_ONLY": "C" },
            "translateBlocks": false,
            "purge": true
        }),
    )
    .unwrap();

    let d = s.doc().unwrap();
    let vp = match &d.layouts.iter().next().unwrap().entities.iter().next().unwrap().kind {
        EntityKind::Viewport(v) => v,
        _ => panic!("expected viewport"),
    };
    assert_eq!(vp.frozen_layers, vec!["B".to_string(), "C".to_string()]);
    assert!(d.layer("BLK_ONLY").is_some(), "still-referenced layer in skipped block must not be purged");
}

#[test]
fn laytrans_rejects_conflicting_mapping_file_and_dedups_viewport_lists() {
    init_io();
    let dir = temp_folder("laytrans-dedup");
    let conflict_path = dir.join("conflict.layers.json");
    std::fs::write(&conflict_path, r#"{"cadcraftLayerMapping":1,"mappings":{"OLD":"A-WALL","old":"A-DOOR"}}"#).unwrap();

    let mut s = Session::new();
    let r = s.execute("laytrans", &json!({ "mappingFile": conflict_path.to_str().unwrap() }));
    assert!(r.is_err(), "conflicting case-insensitive keys in mappingFile must fail");

    {
        let d = s.doc_mut().unwrap();
        d.layers.push(Layer::new("A"));
        d.layers.push(Layer::new("B"));
        let vh = d.new_handle();
        let vp = Viewport {
            center: Vec3::ZERO,
            width: 10.0,
            height: 10.0,
            view_center: cadcraft_doc::geom::Vec2::ZERO,
            view_height: 10.0,
            id: 2,
            locked: false,
            frozen_layers: vec!["A".into(), "B".into()],
            layer_colors: vec![("A".into(), Color::Index(1)), ("B".into(), Color::Index(3))],
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            extra: Vec::new(),
            twist: 0.0,
        };
        let layout = d.layouts.iter_mut().next().unwrap();
        layout.entities.push(Entity::new(vh, EntityKind::Viewport(vp)));
    }
    s.execute("laytrans", &json!({ "map": { "A": "C", "B": "C" } })).unwrap();
    let d = s.doc().unwrap();
    let vp = match &d.layouts.iter().next().unwrap().entities.iter().next().unwrap().kind {
        EntityKind::Viewport(v) => v,
        _ => panic!("expected viewport"),
    };
    assert_eq!(vp.frozen_layers, vec!["C".to_string()]);
    assert_eq!(vp.layer_colors, vec![("C".to_string(), Color::Index(1))]);
}

#[test]
fn checkstandards_audits_and_fixes_insert_attrib_overrides_and_layer_handles() {
    init_io();
    let dir = temp_folder("audit-attrib-overrides");
    let mut std_doc = Drawing::new_metric();
    std_doc.layers.push(Layer::new("0"));
    let dws_path = dir.join("std.dws");
    write_drawing(&dws_path, &std_doc);

    let mut s = Session::new();
    let ins_hex = {
        let d = s.doc_mut().unwrap();
        d.layers.push(Layer::new("ATTR_LAYER"));
        d.blocks.insert("TAG_BLK".into(), Arc::new(Block::new("TAG_BLK")));
        let ih = d.new_handle();
        let hex = ih.hex();
        let mut ins = Insert { block: "TAG_BLK".into(), ..Insert::default() };
        ins.attribs.push(Attrib {
            tag: "ROOM".into(),
            text: Text {
                insert: Vec3::ZERO,
                align_pt: None,
                height: 2.5,
                value: "101".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: HAlign::Left,
                valign: VAlign::Baseline,
                backwards: false,
                upside_down: false,
            },
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: AttribProps {
                layer: Some("ATTR_LAYER".into()),
                color: Some(Color::Index(1)),
                linetype: Some("DASHED".into()),
                lineweight: Some(Lineweight::Mm100(50)),
            },
            multiline: None,
            modes: AttribModes::default(),
        });
        let mut e = Entity::new(ih, EntityKind::Insert(ins));
        e.common.layer = "0".into();
        d.model.push(e);
        hex
    };

    let report = s.execute("checkstandards", &json!({ "standards": [dws_path.to_str().unwrap()], "checkByLayer": true, "fix": false })).unwrap();
    let violations = report["violations"].as_array().unwrap();
    assert!(
        violations
            .iter()
            .any(|v| v["kind"] == "nonStandardName" && v["name"] == "ATTR_LAYER" && v["handles"].as_array().unwrap().iter().any(|h| h == &ins_hex)),
        "attrib-only layer must include insert handle: {report}"
    );
    assert!(
        violations.iter().any(|v| v["kind"] == "entityOverride" && v["handles"] == json!([ins_hex])),
        "attrib overrides must be flagged: {report}"
    );

    s.execute("checkstandards", &json!({ "standards": [dws_path.to_str().unwrap()], "checkByLayer": true, "fix": true })).unwrap();
    let after = s.execute("checkstandards", &json!({ "standards": [dws_path.to_str().unwrap()], "checkByLayer": true, "fix": false })).unwrap();
    let overrides_left = after["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "entityOverride").count();
    assert_eq!(overrides_left, 0, "all attrib overrides must be cleared: {after}");

    let ih = cadcraft_doc::Handle::parse_hex(&ins_hex).unwrap();
    let ins_after = s.doc().unwrap().entity(ih).expect("insert remains in drawing");
    let EntityKind::Insert(ins) = &ins_after.kind else { panic!("expected Insert") };
    assert_eq!(ins.attribs[0].props.color, Some(Color::ByLayer));
    assert_eq!(ins.attribs[0].props.linetype.as_deref(), Some("ByLayer"));
    assert_eq!(ins.attribs[0].props.lineweight, Some(Lineweight::ByLayer));
}

#[test]
fn checkstandards_reports_placed_zoom_handles_separately_from_block_definition_handles() {
    init_io();
    let dir = temp_folder("zoom-handles");
    let dws_path = dir.join("std.dws");
    write_drawing(&dws_path, &Drawing::new_metric());

    let mut s = Session::new();
    let (placed_def_hex, placed_ins_hex, override_def_hex, unplaced_def_hex) = {
        let d = s.doc_mut().unwrap();
        d.layers.push(Layer::new("BAD_PLACED"));
        d.layers.push(Layer::new("BAD_UNPLACED"));

        let mut placed_blk = Block::new("PLACED_BLK");
        let placed_def_h = d.new_handle();
        let mut line = Entity::new(placed_def_h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(2.0, 0.0, 0.0) }));
        line.common.layer = "BAD_PLACED".into();
        line.common.color = Color::Index(3);
        placed_blk.entities.push(line);
        d.blocks.insert("PLACED_BLK".into(), Arc::new(placed_blk));

        let mut unplaced_blk = Block::new("UNPLACED_BLK");
        let unplaced_def_h = d.new_handle();
        let mut uline = Entity::new(unplaced_def_h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(3.0, 0.0, 0.0) }));
        uline.common.layer = "BAD_UNPLACED".into();
        uline.common.color = Color::Index(5);
        unplaced_blk.entities.push(uline);
        d.blocks.insert("UNPLACED_BLK".into(), Arc::new(unplaced_blk));

        let ins_h = d.new_handle();
        let mut ins = Entity::new(ins_h, EntityKind::Insert(Insert { block: "PLACED_BLK".into(), ..Insert::default() }));
        ins.common.layer = "0".into();
        d.model.push(ins);

        (placed_def_h.hex(), ins_h.hex(), placed_def_h.hex(), unplaced_def_h.hex())
    };

    let report = s.execute("checkstandards", &json!({ "standards": [dws_path.to_str().unwrap()], "checkByLayer": true })).unwrap();
    let violations = report["violations"].as_array().unwrap();

    let bad_placed = violations.iter().find(|v| v["kind"] == "nonStandardName" && v["name"] == "BAD_PLACED").unwrap();
    assert_eq!(bad_placed["handles"], json!([placed_def_hex]));
    assert_eq!(bad_placed["zoomHandles"], json!([placed_ins_hex]));

    let bad_unplaced = violations.iter().find(|v| v["kind"] == "nonStandardName" && v["name"] == "BAD_UNPLACED").unwrap();
    assert_eq!(bad_unplaced["handles"], json!([unplaced_def_hex]));
    assert!(bad_unplaced.get("zoomHandles").is_none(), "unplaced block has no zoomHandles: {bad_unplaced}");

    let override_placed = violations.iter().find(|v| v["id"] == format!("override:{override_def_hex}")).unwrap();
    assert_eq!(override_placed["handles"], json!([override_def_hex]));
    assert_eq!(override_placed["zoomHandles"], json!([placed_ins_hex]));

    let override_unplaced = violations.iter().find(|v| v["id"] == format!("override:{unplaced_def_hex}")).unwrap();
    assert_eq!(override_unplaced["handles"], json!([unplaced_def_hex]));
    assert!(override_unplaced.get("zoomHandles").is_none());
}

#[test]
fn checkstandards_preserves_custom_arrow_dim_blocks_and_reports_warning() {
    init_io();
    let dir = temp_folder("custom-arrow");
    let mut std_doc = Drawing::new_metric();
    std_doc.dim_styles.push(DimStyle { name: "CUSTOM_DIM".into(), arrow_block: "HEAD".into(), scale: 2.0, ..DimStyle::default() });
    let dws_path = dir.join("custom.dws");
    write_drawing(&dws_path, &std_doc);

    let mut s = Session::new();
    let dim_h = {
        let d = s.doc_mut().unwrap();
        d.dim_styles.push(DimStyle { name: "CUSTOM_DIM".into(), arrow_block: "HEAD".into(), scale: 1.0, ..DimStyle::default() });
        d.blocks.insert("*D1".into(), Arc::new(Block::new("*D1")));
        let h = d.new_handle();
        let dm = Dimension {
            kind: DimKind::Linear { rotation: 0.0 },
            defpt: Vec3::new(10.0, 5.0, 0.0),
            text_mid: Vec3::new(5.0, 5.0, 0.0),
            p13: Vec3::ZERO,
            p14: Vec3::new(10.0, 0.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: String::new(),
            style: "CUSTOM_DIM".into(),
            measurement: 10.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: Some("*D1".into()),
            insertion_point: Vec3::ZERO,
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: DimMarks::default(),
        };
        d.model.push(Entity::new(h, EntityKind::Dimension(dm)));
        h
    };

    let fixed = s.execute("checkstandards", &json!({ "standards": [dws_path.to_str().unwrap()], "fix": true })).unwrap();
    assert!(
        fixed["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|m| m.contains("HEAD"))),
        "must warn when custom arrow prevents safe regen: {fixed}"
    );
    let d = s.doc().unwrap();
    let EntityKind::Dimension(dm) = &d.entity(dim_h).unwrap().kind else { panic!("expected Dimension") };
    assert_eq!(dm.block.as_deref(), Some("*D1"), "saved custom-arrow dimension block must be preserved");
    assert_eq!(d.dim_style("CUSTOM_DIM").unwrap().scale, 1.0, "style must not be mutated without safe regen");
}

#[test]
fn checkstandards_import_arrow_block_remaps_handles_and_preserves_byblock() {
    init_io();
    let dir = temp_folder("arrow-handles");
    let mut std_doc = Drawing::new_metric();

    let mut arrow = Block::new("CUSTOM_ARROW");
    let line_h = cadcraft_doc::Handle(10);
    let mut line = Entity::new(line_h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.5, 0.0) }));
    line.common.color = Color::ByBlock;
    arrow.entities.push(line);

    let hatch_h = cadcraft_doc::Handle(11);
    let mut hatch = Entity::new(
        hatch_h,
        EntityKind::Hatch(Hatch {
            pattern: "SOLID".into(),
            solid: true,
            scale: 1.0,
            angle: 0.0,
            loops: vec![HatchLoop {
                vertices: vec![PolyVertex::new(Vec2::ZERO), PolyVertex::new(Vec2::new(1.0, 0.0)), PolyVertex::new(Vec2::new(1.0, 0.5))],
                outer: true,
                boundary_flags: None,
                sources: vec![line_h],
            }],
            associative: true,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Default::default(),
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        }),
    );
    hatch.common.color = Color::ByBlock;
    arrow.entities.push(hatch);
    std_doc.blocks.insert("CUSTOM_ARROW".into(), Arc::new(arrow));
    std_doc.dim_styles.push(DimStyle { name: "ARROW_STD".into(), arrow_block: "CUSTOM_ARROW".into(), scale: 2.0, ..DimStyle::default() });
    let dws_path = dir.join("arrow.dws");
    write_drawing(&dws_path, &std_doc);
    let on_disk = cadcraft_io::read(&std::fs::read(&dws_path).unwrap(), &dws_path).unwrap();
    let std_ents: Vec<&Arc<Entity>> = on_disk.block("CUSTOM_ARROW").unwrap().entities.iter().collect();
    let std_line_h = std_ents.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle;
    let std_hatch_h = std_ents.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;

    let mut s = Session::new();
    {
        let d = s.doc_mut().unwrap();
        // Advance host handle seed past the serialized standard handles and place entities on them.
        let mut h = d.new_handle();
        let target = std_line_h.0.max(std_hatch_h.0);
        while h.0 <= target {
            if h == std_line_h || h == std_hatch_h {
                d.model.push(Entity::new(h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(5.0, 0.0, 0.0) })));
            }
            h = d.new_handle();
        }
        d.dim_styles.push(DimStyle { name: "ARROW_STD".into(), scale: 1.0, ..DimStyle::default() });
    }

    s.execute("checkstandards", &json!({ "standards": [dws_path.to_str().unwrap()], "fix": true })).unwrap();
    let d = s.doc().unwrap();
    let imported = d.block("CUSTOM_ARROW").expect("arrow block imported");
    let ents: Vec<&Arc<Entity>> = imported.entities.iter().collect();
    assert_eq!(ents.len(), 2);
    let imp_line = ents.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap();
    let imp_hatch = ents.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap();
    assert_ne!(imp_line.handle, std_line_h, "imported line handle must be freshly allocated");
    assert_ne!(imp_hatch.handle, std_hatch_h, "imported hatch handle must be freshly allocated");
    assert!(d.model.get(imp_line.handle).is_none(), "imported line handle must not collide with host entities");
    assert!(d.model.get(imp_hatch.handle).is_none(), "imported hatch handle must not collide with host entities");
    assert_eq!(imp_line.common.color, Color::ByBlock);
    assert_eq!(imp_hatch.common.color, Color::ByBlock);
    let EntityKind::Hatch(h) = &imp_hatch.kind else { panic!("expected Hatch") };
    assert_eq!(h.loops[0].sources, vec![imp_line.handle], "internal source handle must remap to imported line handle");
}

#[test]
fn checkstandards_linetype_diff_reports_same_length_element_and_resolves_named_shx_style() {
    init_io();
    let dir = temp_folder("linetype-details");
    let mut std_doc = Drawing::new_metric();
    std_doc.text_styles.push(TextStyle { name: "Notes.shx".into(), font: "simplex.shx".into(), height: 2.5, ..TextStyle::default() });
    std_doc.linetypes.push(Linetype {
        name: "NOTES_LINE".into(),
        description: "Notes line".into(),
        pattern: vec![
            DashElement::dash(0.5),
            DashElement { length: -0.2, text: Some("N".into()), style: Some("Notes.shx".into()), ..DashElement::dash(-0.2) },
        ],
    });
    let dws_path = dir.join("lt.dws");
    write_drawing(&dws_path, &std_doc);

    let mut s = Session::new();
    {
        let d = s.doc_mut().unwrap();
        d.linetypes.push(Linetype {
            name: "NOTES_LINE".into(),
            description: "Notes line".into(),
            pattern: vec![DashElement::dash(1.0), DashElement::dash(-0.2)],
        });
    }

    let report = s.execute("checkstandards", &json!({ "standards": [dws_path.to_str().unwrap()] })).unwrap();
    let lt_v = report["violations"].as_array().unwrap().iter().find(|v| v["id"] == "linetype:mismatch:NOTES_LINE").unwrap();
    let p_diff = lt_v["differences"].as_array().unwrap().iter().find(|d| d["field"] == "pattern").unwrap();
    assert!(p_diff["actual"].as_str().unwrap().contains("dash #1 length"), "expected dash element detail: {p_diff}");
    assert!(p_diff["expected"].as_str().unwrap().contains("dash #1 length"), "expected dash element detail: {p_diff}");

    s.execute("checkstandards", &json!({ "standards": [dws_path.to_str().unwrap()], "fix": true })).unwrap();
    assert!(s.doc().unwrap().text_style("Notes.shx").is_some(), "named style matching .shx suffix must be copied");
}

#[test]
fn laytrans_resolves_attrib_layer_from_attdef_before_insert_fallback() {
    init_io();
    let dir = temp_folder("laytrans-attdef");
    let mut std_doc = Drawing::new_metric();
    std_doc.layers.push(Layer::new("STD-ATTR"));
    let dws_path = dir.join("std.dws");
    write_drawing(&dws_path, &std_doc);

    let mut s = Session::new();
    let (h_non_zero_def, h_zero_def, h_keep_def) = {
        let d = s.doc_mut().unwrap();
        d.layers.push(Layer::new("OLD-ATTR"));
        d.layers.push(Layer::new("HOST-ONLY"));
        d.layers.push(Layer::new("KEEP-LAYER"));

        let mut blk_non_zero = Block::new("BLK_NON_ZERO");
        let def_h = d.new_handle();
        let mut attdef = Entity::new(
            def_h,
            EntityKind::AttDef(Attrib {
                tag: "TAG1".into(),
                text: Text {
                    insert: Vec3::ZERO,
                    align_pt: None,
                    height: 2.5,
                    value: "".into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: HAlign::Left,
                    valign: VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                },
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: AttribProps::default(),
                multiline: None,
                modes: AttribModes::default(),
            }),
        );
        attdef.common.layer = "OLD-ATTR".into();
        blk_non_zero.entities.push(attdef);
        d.blocks.insert("BLK_NON_ZERO".into(), Arc::new(blk_non_zero));

        let mut blk_zero = Block::new("BLK_ZERO");
        let zdef_h = d.new_handle();
        let mut zdef = Entity::new(
            zdef_h,
            EntityKind::AttDef(Attrib {
                tag: "TAG0".into(),
                text: Text {
                    insert: Vec3::ZERO,
                    align_pt: None,
                    height: 2.5,
                    value: "".into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: HAlign::Left,
                    valign: VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                },
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: AttribProps::default(),
                multiline: None,
                modes: AttribModes::default(),
            }),
        );
        zdef.common.layer = "0".into();
        blk_zero.entities.push(zdef);
        d.blocks.insert("BLK_ZERO".into(), Arc::new(blk_zero));

        let mut blk_keep = Block::new("BLK_KEEP");
        let kdef_h = d.new_handle();
        let mut kdef = Entity::new(
            kdef_h,
            EntityKind::AttDef(Attrib {
                tag: "TAGK".into(),
                text: Text {
                    insert: Vec3::ZERO,
                    align_pt: None,
                    height: 2.5,
                    value: "".into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: HAlign::Left,
                    valign: VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                },
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: AttribProps::default(),
                multiline: None,
                modes: AttribModes::default(),
            }),
        );
        kdef.common.layer = "KEEP-LAYER".into();
        blk_keep.entities.push(kdef);
        d.blocks.insert("BLK_KEEP".into(), Arc::new(blk_keep));

        let make_attr = |tag: &str| Attrib {
            tag: tag.into(),
            text: Text {
                insert: Vec3::ZERO,
                align_pt: None,
                height: 2.5,
                value: "V".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: HAlign::Left,
                valign: VAlign::Baseline,
                backwards: false,
                upside_down: false,
            },
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: AttribProps { layer: None, color: Some(Color::Index(2)), linetype: None, lineweight: None },
            multiline: None,
            modes: AttribModes::default(),
        };

        let h1 = d.new_handle();
        let mut i1 =
            Entity::new(h1, EntityKind::Insert(Insert { block: "BLK_NON_ZERO".into(), attribs: vec![make_attr("TAG1")], ..Insert::default() }));
        i1.common.layer = "HOST-ONLY".into();
        d.model.push(i1);

        let h2 = d.new_handle();
        let mut i2 = Entity::new(h2, EntityKind::Insert(Insert { block: "BLK_ZERO".into(), attribs: vec![make_attr("TAG0")], ..Insert::default() }));
        i2.common.layer = "OLD-ATTR".into();
        d.model.push(i2);

        let h3 = d.new_handle();
        let mut i3 = Entity::new(h3, EntityKind::Insert(Insert { block: "BLK_KEEP".into(), attribs: vec![make_attr("TAGK")], ..Insert::default() }));
        i3.common.layer = "OLD-ATTR".into();
        d.model.push(i3);
        (h1, h2, h3)
    };

    s.execute(
        "laytrans",
        &json!({
            "standards": [dws_path.to_str().unwrap()],
            "map": { "OLD-ATTR": "STD-ATTR" },
            "forceByLayer": true,
            "translateBlocks": false,
            "purge": false
        }),
    )
    .unwrap();

    let d = s.doc().unwrap();
    let EntityKind::Insert(i1) = &d.entity(h_non_zero_def).unwrap().kind else { panic!("expected Insert") };
    assert_eq!(i1.attribs[0].props.color, Some(Color::ByLayer), "non-0 ATTDEF layer OLD-ATTR maps to STD-ATTR even when INSERT is unmapped");
    let EntityKind::Insert(i2) = &d.entity(h_zero_def).unwrap().kind else { panic!("expected Insert") };
    assert_eq!(i2.attribs[0].props.color, Some(Color::ByLayer), "layer-0 ATTDEF inherits mapped INSERT layer OLD-ATTR");
    let EntityKind::Insert(i3) = &d.entity(h_keep_def).unwrap().kind else { panic!("expected Insert") };
    assert_eq!(i3.attribs[0].props.color, Some(Color::Index(2)), "unmapped non-0 ATTDEF KEEP-LAYER must not inherit mapped INSERT layer");
}
