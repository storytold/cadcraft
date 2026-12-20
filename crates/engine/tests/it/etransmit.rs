//! Integration tests for ETRANSMIT packaging, path rewriting, binding, folder/ZIP delivery,
//! circular references, missing/refused files, and AutomationRoots enforcement.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{
    Block, DEFAULT_CTB, DataLink, Drawing, Entity, EntityKind, Image, Insert, Layer, Line, PlotStyleTable, Table, TextStyle, XrefStatus,
};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::base64_decode;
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
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("etransmit-it").join(format!("{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    TempFolder(dir)
}

fn write_dxf(path: &Path, d: &Drawing) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let bytes = cadcraft_io::write(d, path.to_str().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn add_line_entity(d: &mut Drawing, x1: f64, y1: f64, x2: f64, y2: f64) {
    let h = d.new_handle();
    d.model.push(Entity::new(h, EntityKind::Line(Line { a: Vec3::new(x1, y1, 0.0), b: Vec3::new(x2, y2, 0.0) })));
}

fn add_image_entity(d: &mut Drawing, name: &str, path: &str) {
    let h = d.new_handle();
    let e = Entity::new(
        h,
        EntityKind::Image(Image {
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: cadcraft_doc::geom::Vec2::new(100.0, 100.0),
            path: path.to_string(),
            name: name.to_string(),
            clip: Vec::new(),
            clipping: false,
            display: 1,
            brightness: 50,
            contrast: 50,
            fade: 0,
            pixel_size: cadcraft_doc::geom::Vec2::new(1.0, 1.0),
            resolution_units: 0,
        }),
    );
    d.model.push(e);
}

fn add_linked_table(d: &mut Drawing, csv_path: &str) {
    let h = d.new_handle();
    let e = Entity::new(
        h,
        EntityKind::Table(Table {
            insert: Vec3::ZERO,
            col_widths: vec![10.0],
            row_heights: vec![5.0],
            cells: vec![vec![Default::default()]],
            style: "Standard".into(),
            text_height: 0.25,
            title: false,
            header: false,
            row_styles: Vec::new(),
            breaks: None,
            data_link: Some(DataLink { path: csv_path.to_string(), start_row: 0 }),
        }),
    );
    d.model.push(e);
}

fn add_xref_block(d: &mut Drawing, name: &str, xref_path: &str, overlay: bool) {
    let eh = d.new_handle();
    let mut blk = Block::new(name);
    blk.xref_path = Some(xref_path.to_string());
    blk.xref_overlay = overlay;
    blk.xref_status = XrefStatus::Loaded;
    blk.entities.push(Entity::new(eh, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(5.0, 0.0, 0.0) })));
    d.blocks.insert(name.to_string(), Arc::new(blk));
    let ih = d.new_handle();
    d.model.push(Entity::new(
        ih,
        EntityKind::Insert(Insert {
            block: name.to_string(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
    ));
}

fn open_path(s: &mut Session, path: &Path) {
    s.execute("open", &json!({ "path": path.to_str().unwrap() })).unwrap();
}

fn open_zip(bytes: &[u8]) -> craft_zip::Archive<'_> {
    craft_zip::Archive::open(bytes, craft_zip::Limits { max_entries: 500, max_total_bytes: 64 << 20 }).unwrap()
}

fn zip_names(archive: &craft_zip::Archive<'_>) -> Vec<String> {
    archive.names().map(|n| n.into_owned()).collect()
}

fn zip_read(archive: &mut craft_zip::Archive<'_>, name: &str) -> Vec<u8> {
    archive.read(name, 16 << 20).unwrap().unwrap()
}

#[test]
fn organized_zip_packages_all_dep_types_deterministically_without_mutating_open_doc() {
    super::refedit_xref::hooks();
    let dir = temp_folder("organized-all");

    // 1. Nested grid xref + nested overlay xref (should NOT be pulled via child).
    let mut grid = Drawing::new_imperial();
    add_line_entity(&mut grid, 0.0, 0.0, 10.0, 0.0);
    write_dxf(&dir.join("raw_xrefs/nested/grid.dxf"), &grid);

    let mut overlay_only = Drawing::new_imperial();
    add_line_entity(&mut overlay_only, 0.0, 1.0, 5.0, 1.0);
    write_dxf(&dir.join("raw_xrefs/nested/overlay.dxf"), &overlay_only);

    // 2. Child xref arch.dxf references grid.dxf (Attach), overlay.dxf (Overlay), and an image.
    std::fs::create_dir_all(dir.join("media")).unwrap();
    std::fs::write(dir.join("media/arch_map.png"), b"PNG-ARCH-MAP").unwrap();
    std::fs::write(dir.join("media/logo.png"), b"PNG-LOGO").unwrap();
    let mut arch = Drawing::new_imperial();
    add_xref_block(&mut arch, "grid", "nested/grid.dxf", false);
    add_xref_block(&mut arch, "ovl", "nested/overlay.dxf", true);
    add_image_entity(&mut arch, "arch_map", "../media/arch_map.png");
    write_dxf(&dir.join("raw_xrefs/arch.dxf"), &arch);

    // 3. SHX font next to main.dxf + CSV data link + custom plot style table.
    std::fs::write(dir.join("custom.shx"), b"AutoCAD-86 shapes 1.0\r\n\x1a\x00").unwrap();
    std::fs::create_dir_all(dir.join("tables")).unwrap();
    std::fs::write(dir.join("tables/schedule.csv"), b"Mark,Desc\nD1,Door\n").unwrap();

    let mut main = Drawing::new_imperial();
    add_xref_block(&mut main, "arch", "raw_xrefs/arch.dxf", false);
    add_image_entity(&mut main, "logo", "media/logo.png");
    add_linked_table(&mut main, "tables/schedule.csv");
    main.text_styles.push(TextStyle { name: "SHXSTYLE".into(), font: "custom.shx".into(), ..TextStyle::default() });
    let mut studio = PlotStyleTable::builtin(DEFAULT_CTB).unwrap();
    studio.name = "studio.ctb".into();
    main.plot_style_tables.push(studio);
    if let Some(layout) = main.layouts.iter_mut().next() {
        layout.page.plot_style_table = "studio.ctb".into();
    }
    let main_path = dir.join("main.dxf");
    write_dxf(&main_path, &main);

    let mut s = Session::new();
    open_path(&mut s, &main_path);

    let inspect = s.execute("etransmit.inspect", &json!({})).unwrap();
    assert_eq!(inspect["drawing"], "main.dxf");
    assert_eq!(inspect["summary"]["missing"], 0);
    assert_eq!(inspect["summary"]["refused"], 0);

    let zip1_path = dir.join("out/pkg1.zip");
    let zip2_path = dir.join("out/pkg2.zip");
    let res = s.execute("etransmit", &json!({ "path": zip1_path.to_str().unwrap(), "notes": "Issue for permit" })).unwrap();
    s.execute("etransmit", &json!({ "path": zip2_path.to_str().unwrap(), "notes": "Issue for permit" })).unwrap();

    let bytes1 = std::fs::read(&zip1_path).unwrap();
    let bytes2 = std::fs::read(&zip2_path).unwrap();
    assert_eq!(bytes1, bytes2, "ZIP archives must be byte-for-byte deterministic");

    let mut archive = open_zip(&bytes1);
    let names = zip_names(&archive);
    assert!(names.contains(&"main.dxf".into()));
    assert!(names.contains(&"transmittal-report.txt".into()));
    assert!(names.contains(&"Xrefs/arch.dxf".into()));
    assert!(names.contains(&"Xrefs/grid.dxf".into()));
    assert!(!names.contains(&"Xrefs/overlay.dxf".into()), "nested overlay xrefs must be skipped");
    assert!(names.contains(&"Images/logo.png".into()));
    assert!(names.contains(&"Images/arch_map.png".into()));
    assert!(names.contains(&"Fonts/custom.shx".into()));
    assert!(names.contains(&"PlotStyles/studio.ctb.json".into()));
    assert!(names.contains(&"DataLinks/schedule.csv".into()));
    assert_eq!(res["summary"]["missing"], 0);

    let report_bytes = zip_read(&mut archive, "transmittal-report.txt");
    let report = std::str::from_utf8(&report_bytes).unwrap();
    assert!(report.contains("Issue for permit"));
    assert!(report.contains("studio.ctb"));

    // Verify rewritten root DXF round-trips through cadcraft_io with organized relative paths.
    let main_dxf = zip_read(&mut archive, "main.dxf");
    let reopened = cadcraft_io::read(&main_dxf, "main.dxf").unwrap();
    assert_eq!(reopened.block("arch").unwrap().xref_path.as_deref(), Some("Xrefs/arch.dxf"));
    let img_path = reopened
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Image(img) => Some(img.path.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(img_path, "Images/logo.png");
    let link_path = reopened
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Table(t) => t.data_link.as_ref().map(|dl| dl.path.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(link_path, "DataLinks/schedule.csv");

    // Verify nested XREF arch.dxf also had its child xref and image paths rewritten relative to Xrefs/.
    let arch_dxf = zip_read(&mut archive, "Xrefs/arch.dxf");
    let reopened_arch = cadcraft_io::read(&arch_dxf, "Xrefs/arch.dxf").unwrap();
    assert_eq!(reopened_arch.block("grid").unwrap().xref_path.as_deref(), Some("grid.dxf"));
    let child_img = reopened_arch
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Image(img) => Some(img.path.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(child_img, "../Images/arch_map.png");

    // Open session drawing must remain completely untouched.
    let session_doc = s.state().unwrap().drawing();
    assert_eq!(session_doc.block("arch").unwrap().xref_path.as_deref(), Some("raw_xrefs/arch.dxf"));
}

#[test]
fn flat_mode_deduplicates_filename_collisions() {
    super::refedit_xref::hooks();
    let dir = temp_folder("flat-collision");

    let mut d1 = Drawing::new_imperial();
    add_line_entity(&mut d1, 0.0, 0.0, 1.0, 0.0);
    write_dxf(&dir.join("a/detail.dxf"), &d1);

    let mut d2 = Drawing::new_imperial();
    add_line_entity(&mut d2, 0.0, 0.0, 2.0, 0.0);
    write_dxf(&dir.join("b/detail.dxf"), &d2);

    std::fs::create_dir_all(dir.join("img1")).unwrap();
    std::fs::create_dir_all(dir.join("img2")).unwrap();
    std::fs::write(dir.join("img1/tex.png"), b"PNG-1").unwrap();
    std::fs::write(dir.join("img2/tex.png"), b"PNG-2").unwrap();

    let mut host = Drawing::new_imperial();
    add_xref_block(&mut host, "d_a", "a/detail.dxf", false);
    add_xref_block(&mut host, "d_b", "b/detail.dxf", false);
    add_image_entity(&mut host, "i1", "img1/tex.png");
    add_image_entity(&mut host, "i2", "img2/tex.png");
    let host_path = dir.join("host.dxf");
    write_dxf(&host_path, &host);

    let mut s = Session::new();
    open_path(&mut s, &host_path);

    let zip_path = dir.join("flat.zip");
    s.execute("etransmit", &json!({ "path": zip_path.to_str().unwrap(), "pathMode": "flat" })).unwrap();

    let flat_bytes = std::fs::read(&zip_path).unwrap();
    let mut archive = open_zip(&flat_bytes);
    let names = zip_names(&archive);
    assert!(names.contains(&"host.dxf".into()));
    assert!(names.contains(&"detail.dxf".into()));
    assert!(names.contains(&"detail_2.dxf".into()));
    assert!(names.contains(&"tex.png".into()));
    assert!(names.contains(&"tex_2.png".into()));

    let reopened = cadcraft_io::read(&zip_read(&mut archive, "host.dxf"), "host.dxf").unwrap();
    assert_eq!(reopened.block("d_a").unwrap().xref_path.as_deref(), Some("detail.dxf"));
    assert_eq!(reopened.block("d_b").unwrap().xref_path.as_deref(), Some("detail_2.dxf"));
}

#[test]
fn bind_xrefs_and_purge_transform_cloned_drawing_only() {
    super::refedit_xref::hooks();
    let dir = temp_folder("bind-purge");

    let mut child = Drawing::new_imperial();
    add_line_entity(&mut child, 0.0, 0.0, 4.0, 0.0);
    write_dxf(&dir.join("part.dxf"), &child);

    let mut host = Drawing::new_imperial();
    add_xref_block(&mut host, "part", "part.dxf", false);
    host.layers.push(Layer { name: "UNUSED_LAYER".into(), ..Layer::default() });
    host.blocks.insert("UNUSED_BLOCK".into(), Arc::new(Block::new("UNUSED_BLOCK")));
    let host_path = dir.join("host.dxf");
    write_dxf(&host_path, &host);

    let mut s = Session::new();
    open_path(&mut s, &host_path);

    for mode in ["bind", "insert"] {
        let zip_path = dir.join(format!("{mode}.zip"));
        s.execute("etransmit", &json!({ "path": zip_path.to_str().unwrap(), "bindXrefs": mode, "purge": true })).unwrap();
        let bind_bytes = std::fs::read(&zip_path).unwrap();
        let mut archive = open_zip(&bind_bytes);
        let names = zip_names(&archive);
        assert!(!names.iter().any(|n| n.ends_with("part.dxf")), "bound xref must not be packaged separately");

        let reopened = cadcraft_io::read(&zip_read(&mut archive, "host.dxf"), "host.dxf").unwrap();
        assert!(reopened.block("part").unwrap().xref_path.is_none());
        assert!(reopened.layer("UNUSED_LAYER").is_none());
        assert!(reopened.block("UNUSED_BLOCK").is_none());
    }

    // Open session still has its un-bound XREF and unused symbols.
    let orig = s.state().unwrap().drawing();
    assert_eq!(orig.block("part").unwrap().xref_path.as_deref(), Some("part.dxf"));
    assert!(orig.layer("UNUSED_LAYER").is_some());
    assert!(orig.block("UNUSED_BLOCK").is_some());
}

#[test]
fn folder_output_and_in_memory_base64_zip() {
    super::refedit_xref::hooks();
    let dir = temp_folder("folder-and-b64");

    std::fs::write(dir.join("photo.png"), b"PNG-BYTES").unwrap();
    let mut host = Drawing::new_imperial();
    add_image_entity(&mut host, "photo", "photo.png");
    let host_path = dir.join("plan.dxf");
    write_dxf(&host_path, &host);

    let mut s = Session::new();
    open_path(&mut s, &host_path);

    // 1. Folder format output.
    let out_dir = dir.join("unpacked");
    let folder_res = s.execute("etransmit", &json!({ "path": out_dir.to_str().unwrap(), "format": "folder" })).unwrap();
    assert_eq!(folder_res["format"], "folder");
    assert!(out_dir.join("plan.dxf").is_file());
    assert!(out_dir.join("Images/photo.png").is_file());
    assert!(out_dir.join("transmittal-report.txt").is_file());
    assert_eq!(std::fs::read(out_dir.join("Images/photo.png")).unwrap(), b"PNG-BYTES");

    // Attempting to write folder again without overwrite fails; overwrite: true succeeds.
    assert!(s.execute("etransmit", &json!({ "path": out_dir.to_str().unwrap(), "format": "folder" })).is_err());
    s.execute("etransmit", &json!({ "path": out_dir.to_str().unwrap(), "format": "folder", "overwrite": true })).unwrap();

    // 2. Path omitted -> base64 ZIP payload.
    let mem_res = s.execute("etransmit", &json!({})).unwrap();
    let b64 = mem_res["data"].as_str().expect("base64 data returned when path is omitted");
    let decoded = base64_decode(b64).expect("valid base64 ZIP");
    let mut arch = open_zip(&decoded);
    assert_eq!(zip_read(&mut arch, "Images/photo.png"), b"PNG-BYTES");
}

#[test]
fn missing_refused_circular_and_automation_roots() {
    super::refedit_xref::hooks();
    let dir = temp_folder("safety-edges");

    let in_root = dir.join("allowed_in");
    let out_root = dir.join("allowed_out");
    let secret_dir = dir.join("outside");
    std::fs::create_dir_all(&in_root).unwrap();
    std::fs::create_dir_all(&out_root).unwrap();
    std::fs::create_dir_all(&secret_dir).unwrap();
    std::fs::write(secret_dir.join("secret.png"), b"SECRET").unwrap();

    // Circular XREFs: a.dxf <-> b.dxf.
    let mut a = Drawing::new_imperial();
    let mut b = Drawing::new_imperial();
    add_xref_block(&mut a, "b_ref", "b.dxf", false);
    add_xref_block(&mut b, "a_ref", "a.dxf", false);
    write_dxf(&in_root.join("b.dxf"), &b);
    write_dxf(&in_root.join("a.dxf"), &a);

    let mut host = Drawing::new_imperial();
    add_xref_block(&mut host, "a_ref", "a.dxf", false);
    add_xref_block(&mut host, "missing_ref", "does_not_exist.dxf", false);
    add_xref_block(&mut host, "unc_ref", r"\\other-host\share\evil.dxf", false);
    add_image_entity(&mut host, "outside_img", secret_dir.join("secret.png").to_str().unwrap());
    let host_path = in_root.join("host.dxf");
    write_dxf(&host_path, &host);

    let mut s = Session::new();
    open_path(&mut s, &host_path);

    let roots = AutomationRoots::new(Some(&in_root), Some(&out_root)).unwrap();
    confine(roots.as_ref(), || {
        // Writing outside allowed_out is refused.
        let blocked_out = secret_dir.join("escape.zip");
        assert!(s.execute("etransmit", &json!({ "path": blocked_out.to_str().unwrap() })).is_err());
        assert!(!blocked_out.exists());

        // Writing inside allowed_out succeeds without infinite loop and flags missing/refused deps.
        let ok_out = out_root.join("pkg.zip");
        let res = s.execute("etransmit", &json!({ "path": ok_out.to_str().unwrap() })).unwrap();
        let files = res["files"].as_array().unwrap();
        assert!(files.iter().any(|f| f["storedPath"] == "does_not_exist.dxf" && f["status"] == "missing"));
        assert!(files.iter().any(|f| f["storedPath"].as_str().is_some_and(|p| p.contains("evil.dxf")) && f["status"] == "refused"));
        assert!(files.iter().any(|f| f["kind"] == "image" && f["status"] == "refused"));

        let out_bytes = std::fs::read(&ok_out).unwrap();
        let archive = open_zip(&out_bytes);
        let names = zip_names(&archive);
        assert!(names.contains(&"Xrefs/a.dxf".into()));
        assert!(names.contains(&"Xrefs/b.dxf".into()));
        assert!(!names.iter().any(|n| n.contains("secret.png")));

        let report = res["report"].as_str().unwrap();
        assert!(report.contains("circular xref reference"));

        // Non-string or blank path is rejected instead of falling back to base64 delivery.
        assert!(s.execute("etransmit", &json!({ "path": 42, "format": "zip" })).is_err());
        assert!(s.execute("etransmit", &json!({ "path": "   ", "format": "zip" })).is_err());

        // Writing a folder package directly into the automation write root is allowed (each entry is authorized).
        let direct_folder = s.execute("etransmit", &json!({ "path": out_root.to_str().unwrap(), "format": "folder" })).unwrap();
        assert_eq!(direct_folder["format"], "folder");
        assert!(out_root.join("host.dxf").is_file());
        assert!(out_root.join("Xrefs/a.dxf").is_file());
        assert!(out_root.join("transmittal-report.txt").is_file());
    });
}

#[test]
fn keep_mode_avoids_reserved_prefix_collision_and_bind_keeps_xref_asset_dir() {
    super::refedit_xref::hooks();
    let dir = temp_folder("prefix-and-bind-dir");

    std::fs::create_dir_all(dir.join("transmittal-report.txt")).unwrap();
    std::fs::write(dir.join("transmittal-report.txt/seal.png"), b"SEAL").unwrap();

    // Root and parts/ each have a distinct logo.png.
    std::fs::write(dir.join("logo.png"), b"ROOT-LOGO").unwrap();
    std::fs::create_dir_all(dir.join("parts")).unwrap();
    std::fs::write(dir.join("parts/logo.png"), b"PART-LOGO").unwrap();

    let mut part = Drawing::new_imperial();
    add_image_entity(&mut part, "part_logo", "logo.png");
    write_dxf(&dir.join("parts/sub.dxf"), &part);

    let mut host = Drawing::new_imperial();
    add_xref_block(&mut host, "sub", "parts/sub.dxf", false);
    add_image_entity(&mut host, "root_logo", "logo.png");
    add_image_entity(&mut host, "seal", "transmittal-report.txt/seal.png");
    let host_path = dir.join("host.dxf");
    write_dxf(&host_path, &host);

    let mut s = Session::new();
    open_path(&mut s, &host_path);

    // Keep mode must relocate `transmittal-report.txt/seal.png` out of the reserved report filename prefix.
    let keep_dir = dir.join("keep_folder");
    s.execute("etransmit", &json!({ "path": keep_dir.to_str().unwrap(), "format": "folder", "pathMode": "keep" })).unwrap();
    assert!(keep_dir.join("transmittal-report.txt").is_file());
    assert!(keep_dir.join("Images/seal.png").is_file());

    // Binding the loaded XREF preserves `parts/logo.png` separately from root's `logo.png`.
    let bind_zip = dir.join("bound.zip");
    s.execute("etransmit", &json!({ "path": bind_zip.to_str().unwrap(), "bindXrefs": "bind" })).unwrap();
    let bind_bytes = std::fs::read(&bind_zip).unwrap();
    let mut arch = open_zip(&bind_bytes);
    let names = zip_names(&arch);
    assert!(names.contains(&"Images/logo.png".into()));
    assert!(names.contains(&"Images/logo_2.png".into()));
    let p1 = zip_read(&mut arch, "Images/logo.png");
    let p2 = zip_read(&mut arch, "Images/logo_2.png");
    assert!([p1, p2].contains(&b"PART-LOGO".to_vec()));
}

#[test]
fn duplicate_plot_styles_and_scoped_data_links_record_distinct_manifest_entries() {
    super::refedit_xref::hooks();
    let dir = temp_folder("manifest-distinct-archive-paths");

    // 1. Shared CSV data link referenced both from root (`sub/bom.csv`) and XREF (`bom.csv`)
    // in organized mode (same canonical file packaged under distinct archive paths).
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/bom.csv"), b"Mark,Qty\nA,1\n").unwrap();

    // 2. XREF with same-named custom plot style `custom.ctb` whose styles differ from host's `custom.ctb`,
    // plus identical missing image path in both root and child to verify unresolved rows stay distinct per drawing.
    let mut part = Drawing::new_imperial();
    add_linked_table(&mut part, "bom.csv");
    add_image_entity(&mut part, "missing_logo", "missing_logo.png");
    let mut part_ctb = PlotStyleTable::builtin(cadcraft_doc::MONOCHROME_CTB).unwrap();
    part_ctb.name = "custom.ctb".into();
    part.plot_style_tables.push(part_ctb);
    if let Some(layout) = part.layouts.iter_mut().next() {
        layout.page.plot_style_table = "custom.ctb".into();
    }
    write_dxf(&dir.join("sub/part.dxf"), &part);

    let mut host = Drawing::new_imperial();
    add_xref_block(&mut host, "part", "sub/part.dxf", false);
    add_linked_table(&mut host, "sub/bom.csv");
    add_image_entity(&mut host, "missing_logo", "missing_logo.png");
    let mut host_ctb = PlotStyleTable::builtin(DEFAULT_CTB).unwrap();
    host_ctb.name = "custom.ctb".into();
    host.plot_style_tables.push(host_ctb);
    if let Some(layout) = host.layouts.iter_mut().next() {
        layout.page.plot_style_table = "custom.ctb".into();
    }
    let host_path = dir.join("host.dxf");
    write_dxf(&host_path, &host);

    let mut s = Session::new();
    open_path(&mut s, &host_path);

    let zip_path = dir.join("out.zip");
    let res = s.execute("etransmit", &json!({ "path": zip_path.to_str().unwrap(), "pathMode": "organized" })).unwrap();
    let files = res["files"].as_array().unwrap();
    let ctb_entries: Vec<_> = files.iter().filter(|f| f["kind"] == "plotStyle").collect();
    assert_eq!(ctb_entries.len(), 2, "both plot styles must appear in manifest: {res}");
    let link_entries: Vec<_> = files.iter().filter(|f| f["kind"] == "dataLink").collect();
    assert_eq!(link_entries.len(), 2, "both scoped data links must appear in manifest: {res}");
    assert!(link_entries.iter().all(|f| f["status"] == "found"), "both CSV links must be found: {link_entries:?}");
    let missing_imgs: Vec<_> = files.iter().filter(|f| f["kind"] == "image" && f["status"] == "missing").collect();
    assert_eq!(missing_imgs.len(), 2, "identical unresolved paths from different drawings stay distinct: {missing_imgs:?}");

    let zip_bytes = std::fs::read(&zip_path).unwrap();
    let mut arch = open_zip(&zip_bytes);
    let names = zip_names(&arch);
    assert!(names.contains(&"PlotStyles/custom.ctb.json".into()));
    assert!(names.contains(&"PlotStyles/custom_2.ctb.json".into()));
    assert!(names.contains(&"DataLinks/bom.csv".into()));
    assert!(names.contains(&"Xrefs/DataLinks/bom.csv".into()));

    let pkg_part = cadcraft_io::read(&zip_read(&mut arch, "Xrefs/part.dxf"), "part.dxf").unwrap();
    let part_ctb = &pkg_part.layouts.iter().next().unwrap().page.plot_style_table;
    assert_eq!(part_ctb, "custom.ctb", "child xref packaged first keeps the base table name");

    let pkg_host = cadcraft_io::read(&zip_read(&mut arch, "host.dxf"), "host.dxf").unwrap();
    let host_ctb = &pkg_host.layouts.iter().next().unwrap().page.plot_style_table;
    assert_eq!(host_ctb, "custom_2.ctb", "colliding host drawing must reference the renamed table");
    assert!(pkg_host.plot_style_tables.iter().any(|t| t.name == "custom_2.ctb"));
}
