//! PDF export with layers, several sheets and hyperlinks (issue #560): drawing layers become
//! optional content groups, `layouts` plots several sheets into one file with page labels, and
//! linked entities get link annotations. The tests read the written file back.

use cadcraft_color::Color;
use cadcraft_doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Insert, Layer, Line, Space, Viewport};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_io::pdf::{MAX_PAGES, pdf_sheets};
use cadcraft_io::{PdfOptions, plot};
use serde_json::json;

use crate::pdf_read::{self, Doc};

fn read(bytes: &[u8]) -> Doc {
    pdf_read::read(bytes)
}

fn ocg_names(doc: &Doc) -> Vec<String> {
    doc.ocgs.iter().map(|g| g.name.clone()).collect()
}

/// The `BDC` marks of a content: the property resource each one names.
fn marks(content: &str) -> Vec<String> {
    pdf_read::ops(content).into_iter().filter(|o| o.op == "BDC").filter_map(|o| o.names.get(1).cloned()).collect()
}

fn add_line(d: &mut Drawing, space: &Space, layer: &str, a: (f64, f64), b: (f64, f64)) -> Handle {
    let line = EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
    d.add(space, Common { layer: layer.into(), ..Default::default() }, line).unwrap()
}

/// Lines on layers "0", "Walls" (red), "Notes" (off) and "Hidden" (frozen), and a block
/// reference on "Doors" whose contents are on layer 0.
fn layered() -> Drawing {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { name: "Walls".into(), color: Color::Index(1), ..Layer::default() });
    d.layers.push(Layer { name: "Notes".into(), on: false, ..Layer::default() });
    d.layers.push(Layer { name: "Hidden".into(), frozen: true, ..Layer::default() });
    d.layers.push(Layer { name: "Doors".into(), ..Layer::default() });
    add_line(&mut d, &Space::Model, "0", (0.0, 0.0), (100.0, 0.0));
    add_line(&mut d, &Space::Model, "Walls", (0.0, 10.0), (100.0, 10.0));
    add_line(&mut d, &Space::Model, "Notes", (0.0, 20.0), (100.0, 20.0));
    add_line(&mut d, &Space::Model, "Hidden", (0.0, 30.0), (100.0, 30.0));
    let leaf = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(5.0, 5.0, 0.0) });
    let mut blk = Block::new("DOOR");
    blk.entities.push(Entity::new(Handle(0x900), leaf));
    d.blocks.insert(blk.name.clone(), std::sync::Arc::new(blk));
    let ins = Insert {
        block: "DOOR".into(),
        insert: Vec3::new(50.0, 40.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    d.add(&Space::Model, Common { layer: "Doors".into(), ..Default::default() }, EntityKind::Insert(ins)).unwrap();
    d
}

fn raw(extra: serde_json::Value) -> serde_json::Value {
    let mut o = json!({"compress": false});
    if let (Some(m), Some(e)) = (o.as_object_mut(), extra.as_object()) {
        m.extend(e.clone());
    }
    o
}

#[test]
fn drawing_layers_become_pdf_layers() {
    let d = layered();
    let doc = read(&plot(&d, &Space::Model, &raw(json!({}))).unwrap());
    // Plotted layers only, in drawing order of first use; block contents on layer 0 are on
    // the block reference's layer. None starts hidden.
    assert_eq!(ocg_names(&doc), ["0", "Walls", "Doors"]);
    assert!(doc.ocgs.iter().all(|g| !g.off));
    // One sheet: the viewer opens with its layer panel.
    assert_eq!(doc.page_mode.as_deref(), Some("UseOC"));
    // The page maps its marks to the groups, and the marked sections are balanced.
    let page = &doc.pages[0];
    let groups: Vec<&str> = page.properties.iter().map(|(_, g)| g.as_str()).collect();
    for n in ["0", "Walls", "Doors"] {
        assert!(groups.contains(&n), "{n} in {groups:?}");
    }
    let c = &page.content;
    assert_eq!(pdf_read::count(c, "BDC"), pdf_read::count(c, "EMC"));
    for m in marks(c) {
        assert!(page.properties.iter().any(|(k, _)| *k == m), "mark {m} is a page property");
    }
    // The red wall line is on Walls.
    let walls = page.properties.iter().find(|(_, g)| g == "Walls").map(|(k, _)| k.clone()).unwrap();
    let ops = pdf_read::ops(c);
    let at = ops.iter().position(|o| o.op == "BDC" && o.names.get(1) == Some(&walls)).unwrap();
    let next = ops[at..].iter().find(|o| o.op == "RG").unwrap();
    assert_eq!(next.nums, [1.0, 0.0, 0.0], "{c}");
    // Marked content inside the clip's q/Q.
    let first_bdc = ops.iter().position(|o| o.op == "BDC").unwrap();
    let last_emc = ops.iter().rposition(|o| o.op == "EMC").unwrap();
    let clip = ops.iter().position(|o| o.op == "W").unwrap();
    let last_q = ops.iter().rposition(|o| o.op == "Q").unwrap();
    assert!(clip < first_bdc && last_emc < last_q, "marked content inside the clip's q/Q");
}

#[test]
fn layers_that_are_off_are_included_hidden_on_request() {
    let d = layered();
    let doc = read(&plot(&d, &Space::Model, &raw(json!({"offLayers": true}))).unwrap());
    let names = ocg_names(&doc);
    assert!(names.contains(&"Notes".to_string()) && !names.contains(&"Hidden".to_string()), "{names:?}");
    let off: Vec<&str> = doc.ocgs.iter().filter(|g| g.off).map(|g| g.name.as_str()).collect();
    assert_eq!(off, ["Notes"]);
    // Without layers, no optional content at all.
    let flat = read(&plot(&d, &Space::Model, &raw(json!({"layers": false}))).unwrap());
    assert!(flat.ocgs.is_empty() && flat.page_mode.is_none());
    assert_eq!(pdf_read::count(flat.content(), "BDC"), 0);
}

#[test]
fn layers_that_are_off_are_plotted_only_on_request() {
    let d = layered();
    let strokes = |o: serde_json::Value| {
        let doc = read(&plot(&d, &Space::Model, &raw(o)).unwrap());
        pdf_read::drawn(doc.content()).iter().filter(|o| o.op == "m").count()
    };
    // By default Notes (off) and Hidden (frozen) aren't drawn: the four lines less those two,
    // plus the door.
    let plain = strokes(json!({}));
    assert_eq!(plain, 3, "lines on 0 and Walls, and the door leaf");
    // `offLayers` adds Notes (on a hidden PDF layer), never the frozen layer; it needs PDF layers.
    assert_eq!(strokes(json!({"offLayers": true})), 4);
    assert_eq!(strokes(json!({"layers": false, "offLayers": true})), plain);
}

#[test]
fn viewport_contents_keep_their_layers() {
    let mut d = layered();
    let paper = Space::Paper("Layout1".into());
    let vp = Viewport {
        center: Vec3::new(150.0, 100.0, 0.0),
        width: 200.0,
        height: 150.0,
        view_center: Vec2::new(50.0, 20.0),
        view_height: 80.0,
        id: 2,
        locked: false,
        frozen_layers: vec!["Walls".into()],
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        from_below: false,
        extra: Vec::new(),
        twist: 0.0,
    };
    d.add(&paper, Common { layer: "Viewports".into(), ..Default::default() }, EntityKind::Viewport(vp)).unwrap();
    add_line(&mut d, &paper, "Title", (10.0, 10.0), (50.0, 10.0));
    let names = ocg_names(&read(&plot(&d, &paper, &raw(json!({}))).unwrap()));
    // The viewport's frozen layer is left out; the model layers seen through it are kept.
    for n in ["Viewports", "0", "Doors", "Title"] {
        assert!(names.contains(&n.to_string()), "{n} in {names:?}");
    }
    assert!(!names.contains(&"Walls".to_string()));
}

#[test]
fn several_sheets_in_one_file_with_page_labels() {
    let mut d = layered();
    add_line(&mut d, &Space::Paper("Layout1".into()), "Walls", (10.0, 10.0), (50.0, 10.0));
    let doc = read(&plot(&d, &Space::Model, &raw(json!({"layouts": ["model", "LAYOUT1"]}))).unwrap());
    // "all": model (it has objects), then every layout in tab order.
    let all = read(&plot(&d, &Space::Model, &raw(json!({"layouts": "All"}))).unwrap());
    assert_eq!(all.labels, ["Model", "Layout1", "Layout2"]);
    assert_eq!(doc.pages.len(), 2);
    assert_eq!(doc.labels, ["Model", "Layout1"]);
    // Each page has its own sheet: model on A4 landscape, the layout on its page setup.
    for p in &doc.pages {
        assert!(pdf_read::ops(&p.content).iter().any(|o| o.op == "RG" && o.nums == [1.0, 0.0, 0.0]), "the red wall line: {}", p.content);
    }
    let size = |p: &pdf_read::Page| (p.media[2] - p.media[0], p.media[3] - p.media[1]);
    assert!((size(&doc.pages[0]).0 - 841.89).abs() < 0.01 && (size(&doc.pages[0]).1 - 595.276).abs() < 0.01);
    // The library call does the same.
    let o = PdfOptions { compress: false, ..PdfOptions::default() };
    let doc2 = read(&pdf_sheets(&d, &[Space::Paper("Layout1".into()), Space::Model], &o).unwrap());
    assert_eq!(doc2.labels, ["Layout1", "Model"]);
    // Title: the first page's label unless given.
    assert_eq!(doc2.title.as_deref(), Some("Layout1"));
    assert_eq!((doc2.creator.as_deref(), doc2.producer.as_deref()), (Some("CADCraft"), Some("CADCraft")));
}

#[test]
fn several_sheets_share_one_pdf_layer_per_drawing_layer() {
    let mut d = layered();
    add_line(&mut d, &Space::Paper("Layout1".into()), "Walls", (10.0, 10.0), (50.0, 10.0));
    let doc = read(&plot(&d, &Space::Model, &raw(json!({"layouts": ["model", "LAYOUT1"]}))).unwrap());
    assert_eq!(ocg_names(&doc).iter().filter(|n| *n == "Walls").count(), 1);
    for p in &doc.pages {
        assert!(p.properties.iter().any(|(_, g)| g == "Walls"));
    }
    // Several sheets: no layer panel forced open.
    assert!(doc.page_mode.is_none());
}

#[test]
fn bad_sheet_lists_are_errors() {
    let d = layered();
    for o in [json!({"layouts": []}), json!({"layouts": ["Nope"]}), json!({"layouts": "Model"}), json!({"layouts": [1]})] {
        assert!(plot(&d, &Space::Model, &o).is_err(), "{o}");
    }
    let many: Vec<&str> = vec!["Model"; MAX_PAGES + 1];
    assert!(plot(&d, &Space::Model, &json!({ "layouts": many })).is_err());
    assert!(pdf_sheets(&d, &[], &PdfOptions::default()).is_err());
}

#[test]
fn hyperlinks_become_link_annotations() {
    let mut d = layered();
    let h = add_line(&mut d, &Space::Model, "Walls", (0.0, 50.0), (100.0, 50.0));
    let links = json!([
        {"handle": h.hex(), "url": "https://example.com/a(1)"},
        {"handle": h.0, "url": "javascript:alert(1)"},
        {"handle": "FFFFFF", "url": "https://example.com/none"},
        {"handle": h.hex(), "url": "https://example.com/ü"},
        {"url": "https://example.com/no-handle"},
    ]);
    let doc = read(&plot(&d, &Space::Model, &raw(json!({ "links": links }))).unwrap());
    let annots = &doc.pages[0].links;
    assert_eq!(annots.len(), 2);
    assert_eq!(annots[0].uri, "https://example.com/a(1)");
    assert_eq!(annots[1].uri, "https://example.com/%C3%BC");
    // The rectangle is inside the A4 landscape sheet and wide like the line.
    let v = annots[0].rect;
    assert!(v[0] >= 0.0 && v[2] <= 841.9 && v[1] >= 0.0 && v[3] <= 595.3 && v[2] - v[0] > 100.0, "{v:?}");
}

/// A linked line on a layer that starts hidden shows nothing at open, so it gets no link area;
/// a linked line on a shown layer still does (#4293).
#[test]
fn a_linked_mark_on_a_layer_that_starts_hidden_has_no_link_area() {
    let mut d = layered();
    let shown = add_line(&mut d, &Space::Model, "Walls", (0.0, 50.0), (100.0, 50.0));
    let hidden = add_line(&mut d, &Space::Model, "Notes", (0.0, 60.0), (100.0, 60.0));
    let links = json!([
        {"handle": shown.hex(), "url": "https://example.com/shown"},
        {"handle": hidden.hex(), "url": "https://example.com/hidden"},
    ]);
    let doc = read(&plot(&d, &Space::Model, &raw(json!({"offLayers": true, "links": links}))).unwrap());
    let uris: Vec<&str> = doc.pages[0].links.iter().map(|l| l.uri.as_str()).collect();
    assert_eq!(uris, ["https://example.com/shown"], "link areas of the shown mark only");
    assert!(doc.ocgs.iter().any(|g| g.name == "Notes" && g.off), "the hidden layer is still written, hidden");
}

fn unusual_names() -> Drawing {
    let mut d = Drawing::new_metric();
    for name in ["a(b)\\c", "Wände", "日本"] {
        d.layers.push(Layer { name: name.into(), ..Layer::default() });
        add_line(&mut d, &Space::Model, name, (0.0, 0.0), (10.0, 10.0));
    }
    d
}

#[test]
fn unusual_layer_names_are_kept() {
    let doc = read(&plot(&unusual_names(), &Space::Model, &raw(json!({}))).unwrap());
    assert_eq!(ocg_names(&doc), ["a(b)\\c", "Wände", "日本"]);
}

#[test]
fn unusual_titles_are_kept() {
    let doc = read(&plot(&unusual_names(), &Space::Model, &raw(json!({"title": "Plan ü (1)\\"}))).unwrap());
    assert_eq!(doc.title.as_deref(), Some("Plan ü (1)\\"));
}

#[test]
fn layers_past_the_cap_print_without_a_pdf_layer() {
    // One more drawing layer than a file has PDF layers (4096).
    let mut d = Drawing::new_metric();
    for i in 0..4097 {
        let name = format!("L{i}");
        d.layers.push(Layer { name: name.clone(), ..Layer::default() });
        add_line(&mut d, &Space::Model, &name, (0.0, f64::from(i)), (10.0, f64::from(i)));
    }
    let doc = read(&plot(&d, &Space::Model, &raw(json!({}))).unwrap());
    assert_eq!(doc.ocgs.len(), 4096);
    assert!(!ocg_names(&doc).contains(&"L4096".to_string()));
    // Every line is still drawn; only the last is outside marked content.
    let c = doc.content();
    assert_eq!(pdf_read::drawn(c).iter().filter(|o| o.op == "m").count(), 4097);
    assert_eq!((pdf_read::count(c, "BDC"), pdf_read::count(c, "EMC")), (4096, 4096));
}

#[test]
fn off_layers_get_a_pdf_layer_slot_before_the_cap_is_spent() {
    // A hidden-at-open layer past the cap must not end up unmarked (visible by default): it
    // takes a group before on layers do, and drops an on layer instead (#4293).
    let mut d = Drawing::new_metric();
    for i in 0..4096 {
        let name = format!("L{i}");
        d.layers.push(Layer { name: name.clone(), ..Layer::default() });
        add_line(&mut d, &Space::Model, &name, (0.0, f64::from(i)), (10.0, f64::from(i)));
    }
    d.layers.push(Layer { name: "OffLast".into(), on: false, ..Layer::default() });
    add_line(&mut d, &Space::Model, "OffLast", (0.0, 0.0), (10.0, 0.0));
    let doc = read(&plot(&d, &Space::Model, &raw(json!({"offLayers": true}))).unwrap());
    assert_eq!(doc.ocgs.len(), 4096);
    let off: Vec<&str> = doc.ocgs.iter().filter(|g| g.off).map(|g| g.name.as_str()).collect();
    assert_eq!(off, ["OffLast"], "an off layer must be registered hidden, not left unmarked");
}

#[test]
fn off_layers_past_the_cap_are_left_out_rather_than_shown_unmarked() {
    // 4097 hidden-at-open layers: the first 4096 get hidden groups, the last is left out of the
    // content instead of being written unmarked and visible by default (#4293).
    let mut d = Drawing::new_metric();
    for i in 0..4097 {
        let name = format!("Off{i}");
        d.layers.push(Layer { name: name.clone(), on: false, ..Layer::default() });
        add_line(&mut d, &Space::Model, &name, (0.0, f64::from(i)), (10.0, f64::from(i)));
    }
    let doc = read(&plot(&d, &Space::Model, &raw(json!({"offLayers": true}))).unwrap());
    assert_eq!(doc.ocgs.len(), 4096);
    assert!(doc.ocgs.iter().all(|g| g.off), "all hidden layers start hidden");
    let c = doc.content();
    assert_eq!(pdf_read::drawn(c).iter().filter(|o| o.op == "m").count(), 4096, "only layers with a hidden PDF layer are written");
    assert_eq!((pdf_read::count(c, "BDC"), pdf_read::count(c, "EMC")), (4096, 4096));
}

#[test]
fn portrait_media_turns_landscape_sheets_for_printers() {
    let d = layered();
    let page = |o: serde_json::Value| read(&plot(&d, &Space::Model, &o).unwrap()).pages.into_iter().next().unwrap();
    // The page's transforms (`cm`): the writer's own y flip, and the quarter turn when turned.
    let cms = |p: &pdf_read::Page| -> Vec<Vec<f64>> { pdf_read::ops(&p.content).into_iter().filter(|o| o.op == "cm").map(|o| o.nums).collect() };
    let plain = page(json!({ "paper": "Letter", "landscape": true }));
    assert_eq!(plain.media, [0.0, 0.0, 792.0, 612.0]);
    assert!(cms(&plain).is_empty());
    // On portrait media: a portrait page, the sheet turned a quarter turn counterclockwise.
    let turned = page(json!({ "paper": "Letter", "landscape": true, "portraitMedia": true }));
    assert_eq!(turned.media, [0.0, 0.0, 612.0, 792.0]);
    assert!(cms(&turned).iter().any(|m| m == &[0.0, 1.0, -1.0, 0.0, 612.0, 0.0]), "{:?}", cms(&turned));
    // A portrait sheet is not turned.
    let portrait = page(json!({ "paper": "Letter", "landscape": false, "portraitMedia": true }));
    assert_eq!(portrait.media, [0.0, 0.0, 612.0, 792.0]);
    assert!(cms(&portrait).is_empty());
}

fn plot_a4_with_saved_rotation(rotation: i64, options: serde_json::Value) -> pdf_read::Page {
    let mut d = Drawing::new_metric();
    let space = Space::Paper("Layout1".into());
    add_line(&mut d, &space, "0", (20.0, 20.0), (120.0, 20.0));
    add_line(&mut d, &space, "0", (120.0, 20.0), (120.0, 60.0));

    let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
    page.paper = "A4".into();
    page.width_mm = 210.0;
    page.height_mm = 297.0;
    page.landscape = matches!(rotation, 1 | 3);
    page.file_paper = Some((210.0, 297.0, rotation));
    let dxf = cadcraft_io::write(&d, "rotation.dxf").unwrap();
    let reopened = cadcraft_io::read(&dxf, "rotation.dxf").unwrap();
    assert_eq!(reopened.layout("Layout1").unwrap().page.file_paper, Some((210.0, 297.0, rotation)));
    read(&plot(&reopened, &space, &raw(options)).unwrap()).pages.into_iter().next().unwrap()
}

fn check_saved_half_turn(size_mm: (f64, f64), options: serde_json::Value, turns: bool) {
    let points = |page: &pdf_read::Page| -> Vec<Vec<f64>> {
        pdf_read::drawn(&page.content).into_iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).map(|o| o.nums).collect()
    };
    for (a, b) in [(0, 2), (1, 3)] {
        let (normal, opposite) = (plot_a4_with_saved_rotation(a, options.clone()), plot_a4_with_saved_rotation(b, options.clone()));
        assert_eq!(normal.media, opposite.media, "group 73 values {a} and {b} must keep the same page size; options: {options}");
        let (w, h) = if a == 0 { size_mm } else { (size_mm.1, size_mm.0) };
        assert!(
            (normal.media[2] - w * 72.0 / 25.4).abs() < 0.02 && (normal.media[3] - h * 72.0 / 25.4).abs() < 0.02,
            "wrong media for group 73 {a}: {:?}; options: {options}",
            normal.media
        );
        let (first, second) = (points(&normal), points(&opposite));
        assert!(!first.is_empty(), "the asymmetric mark must be plotted");
        if !turns {
            assert_eq!(first, second, "different paper must not use the saved half-turn; options: {options}");
            continue;
        }
        assert_ne!(first, second, "opposite group 73 rotations {a} and {b} must not plot identical marks; options: {options}");
        assert_eq!(first.len(), second.len());
        for (p, q) in first.iter().zip(&second) {
            assert!(
                (p[0] + q[0] - normal.media[2]).abs() < 0.02 && (p[1] + q[1] - normal.media[3]).abs() < 0.02,
                "group 73 values {a} and {b}: {p:?} and {q:?} must differ by a half-turn about the page centre; options: {options}"
            );
        }
    }
}

#[test]
fn opposite_dxf_plot_rotations_turn_the_pdf_marks() {
    check_saved_half_turn((210.0, 297.0), json!({}), true);
    check_saved_half_turn((210.0, 297.0), json!({"width": 210.0, "height": 297.0}), true);
}

#[test]
fn a_small_paper_size_difference_keeps_the_saved_half_turn() {
    check_saved_half_turn((209.9, 297.0), json!({"width": 209.9, "height": 297.0}), true);
}

#[test]
fn reversed_paper_dimensions_keep_the_saved_half_turn() {
    check_saved_half_turn((210.0, 297.0), json!({"width": 297.0, "height": 210.0}), true);
}

#[test]
fn different_paper_does_not_inherit_the_saved_half_turn() {
    check_saved_half_turn((297.0, 420.0), json!({"width": 297.0, "height": 420.0}), false);
    check_saved_half_turn((210.0, 296.4), json!({"width": 210.0, "height": 296.4}), false);
}

#[test]
fn saving_a_resized_layout_keeps_its_plotted_half_turn_and_current_size() {
    let space = Space::Paper("Layout1".into());
    let points = |p: &pdf_read::Page| -> Vec<Vec<f64>> {
        pdf_read::drawn(&p.content).into_iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).map(|o| o.nums).collect()
    };
    for (w, h, rotation) in [(210.0, 297.0, 2), (210.0, 297.0, 3), (297.0, 210.0, 2), (297.0, 210.0, 3)] {
        let mut d = Drawing::new_metric();
        add_line(&mut d, &space, "0", (20.0, 20.0), (120.0, 60.0));
        let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.paper = "A4".into();
        page.width_mm = 210.0;
        page.height_mm = 297.0;
        page.landscape = (rotation == 3) != (w > h);
        page.file_paper = Some((w, h, rotation));
        let reopen = |drawing: &Drawing| cadcraft_io::read(&cadcraft_io::write(drawing, "turn.dxf").unwrap(), "turn.dxf").unwrap();
        let mut d = reopen(&d);
        let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        assert_eq!(page.file_paper, Some((w, h, rotation)));
        // Resize the short side, once with the page dimensions in opposite order. Neither
        // edit changes the orientation the saved plot uses.
        let (short, long) = (209.9, 297.0);
        (page.width_mm, page.height_mm) = if w > h { (long, short) } else { (short, long) };
        let plot_page = |drawing: &Drawing| read(&plot(drawing, &space, &raw(json!({}))).unwrap()).pages.into_iter().next().unwrap();
        let before = plot_page(&d);
        let reopened = reopen(&d);
        let actual = &reopened.layout("Layout1").unwrap().page;
        let expected = if w > h { (long, short, rotation) } else { (short, long, rotation) };
        assert_eq!(actual.file_paper, Some(expected));
        assert_eq!((actual.width_mm, actual.height_mm), (short, long));
        let after = plot_page(&reopened);
        assert_eq!(before.media, after.media);
        let (first, second) = (points(&before), points(&after));
        assert!(!first.is_empty());
        assert_eq!(first, second, "saving must not turn the plotted marks");
    }
}

#[test]
fn a_resized_named_page_setup_keeps_its_own_half_turn() {
    use cadcraft_doc::{NamedPageSetup, PageSetup};

    let mut d = Drawing::new_metric();
    d.page_setups.push(NamedPageSetup {
        name: "Saved turn".into(),
        model: false,
        page: PageSetup {
            paper: "A4".into(),
            width_mm: 210.0,
            height_mm: 297.0,
            landscape: true,
            file_paper: Some((297.0, 210.0, 2)),
            ..PageSetup::default()
        },
        file: None,
    });
    let reopen = |drawing: &Drawing| cadcraft_io::read(&cadcraft_io::write(drawing, "setup.dxf").unwrap(), "setup.dxf").unwrap();
    let mut d = reopen(&d);
    assert_eq!(d.page_setups[0].page.file_paper, Some((297.0, 210.0, 2)));
    let page = &mut d.page_setups[0].page;
    page.width_mm = 209.9;
    page.file_paper = None; // A new page given to the setup has no file convention of its own.
    let reopened = reopen(&d);
    let page = &reopened.page_setups[0].page;
    assert_eq!((page.width_mm, page.height_mm, page.landscape), (209.9, 297.0, true));
    assert_eq!(page.file_paper, Some((297.0, 209.9, 2)));
}

#[test]
fn resizing_to_a_square_keeps_the_orientation_and_half_turn_of_layouts_and_named_setups() {
    use cadcraft_doc::{NamedPageSetup, PageSetup};

    for (w, h, rotation) in [(210.2, 210.0, 2), (210.2, 210.0, 3), (210.0, 210.2, 2), (210.0, 210.2, 3)] {
        let landscape = (rotation == 3) != (w > h);
        let page = PageSetup {
            paper: "Custom".into(),
            width_mm: 210.0,
            height_mm: 210.2,
            landscape,
            file_paper: Some((w, h, rotation)),
            ..PageSetup::default()
        };
        let mut d = Drawing::new_metric();
        d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page = page.clone();
        d.page_setups.push(NamedPageSetup { name: "Saved turn".into(), model: false, page, file: None });

        let reopen = |drawing: &Drawing| cadcraft_io::read(&cadcraft_io::write(drawing, "square.dxf").unwrap(), "square.dxf").unwrap();
        let mut d = reopen(&d);
        let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        assert_eq!((page.landscape, page.file_paper), (landscape, Some((w, h, rotation))));
        page.height_mm = 210.0;
        let page = &mut d.page_setups[0].page;
        assert_eq!((page.landscape, page.file_paper), (landscape, Some((w, h, rotation))));
        page.height_mm = 210.0;
        page.file_paper = None; // A named setup also retains its own convention after replacement.

        let reopened = reopen(&d);
        for page in [&reopened.layout("Layout1").unwrap().page, &reopened.page_setups[0].page] {
            assert_eq!((page.width_mm, page.height_mm, page.landscape), (210.0, 210.0, landscape));
            assert_eq!(page.file_paper, Some((210.0, 210.0, if landscape { 3 } else { 2 })));
        }
    }
}

/// The page-space centre and bounds of each image drawn (`Do`): the image's unit square mapped
/// through the transformation matrix it is drawn under.
fn image_boxes(content: &str) -> Vec<((f64, f64), [f64; 4])> {
    let mut stack = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]];
    let mut out = Vec::new();
    for o in pdf_read::ops(content) {
        let ctm = *stack.last().expect("a graphics state");
        match o.op.as_str() {
            "q" => stack.push(ctm),
            "Q" => {
                stack.pop();
            }
            "cm" if o.nums.len() == 6 => {
                let m = [o.nums[0], o.nums[1], o.nums[2], o.nums[3], o.nums[4], o.nums[5]];
                *stack.last_mut().expect("a graphics state") = pdf_read::mul(m, ctm);
            }
            "Do" => {
                let at = |x: f64, y: f64| (ctm[0] * x + ctm[2] * y + ctm[4], ctm[1] * x + ctm[3] * y + ctm[5]);
                let corners = [at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 1.0)];
                let b =
                    corners.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, &(x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]);
                out.push((at(0.5, 0.5), b));
            }
            _ => {}
        }
    }
    out
}

#[test]
fn a_raster_image_turns_with_the_sheet_on_portrait_media() {
    let mut d = layered();
    let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
    d.rasters.insert("site.png", std::sync::Arc::new(cadcraft_doc::Raster::new(2, 2, rgba.to_vec()).unwrap()));
    // Wider than tall and away from the sheet's centre, so a missed turn shows in both its
    // place and its shape.
    let img = cadcraft_doc::Image {
        insert: Vec3::new(10.0, 5.0, 0.0),
        u: Vec3::new(20.0, 0.0, 0.0),
        v: Vec3::new(0.0, 5.0, 0.0),
        size: Vec2::new(2.0, 2.0),
        path: "site.png".into(),
        name: "site".into(),
        clip: Vec::new(),
        clipping: false,
        display: 1,
        brightness: 50,
        contrast: 50,
        fade: 0,
        pixel_size: Vec2::ZERO,
        resolution_units: 0,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Image(img)).unwrap();
    let page = |o: serde_json::Value| read(&plot(&d, &Space::Model, &o).unwrap()).pages.into_iter().next().unwrap();
    let plain = image_boxes(&page(json!({ "paper": "Letter", "landscape": true })).content);
    let turned_page = page(json!({ "paper": "Letter", "landscape": true, "portraitMedia": true }));
    let turned = image_boxes(&turned_page.content);
    assert_eq!((plain.len(), turned.len()), (1, 1), "one image on each page");
    let ((px, py), pb) = plain[0];
    let ((tx, ty), tb) = turned[0];
    // The sheet's (x, y) lands at (h - y, x) on the turned page, h the sheet's height (612 pt).
    assert!((tx - (612.0 - py)).abs() < 0.01 && (ty - px).abs() < 0.01, "plain centre ({px}, {py}), turned ({tx}, {ty})");
    // Its width on the sheet becomes its height on the page.
    assert!(((tb[3] - tb[1]) - (pb[2] - pb[0])).abs() < 0.01 && ((tb[2] - tb[0]) - (pb[3] - pb[1])).abs() < 0.01, "plain {pb:?}, turned {tb:?}");
    // And it stays on the page.
    let m = turned_page.media;
    assert!(tb[0] >= m[0] && tb[1] >= m[1] && tb[2] <= m[2] && tb[3] <= m[3], "{tb:?} outside {m:?}");
}

/// Paper-space 0,0 is the printable area's corner, not the sheet's: the default limits AutoCAD
/// saves for a layout start at minus its margins.
#[test]
fn a_layouts_origin_plots_at_the_printable_corner() {
    let space = Space::Paper("Layout1".into());
    let mut d = Drawing::new_metric();
    add_line(&mut d, &space, "0", (0.0, 0.0), (50.0, 0.0));
    let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
    page.margins_mm = [20.0, 7.0, 5.0, 5.0];
    let doc = read(&plot(&d, &space, &raw(json!({}))).unwrap());
    let mark = pdf_read::drawn(&doc.pages[0].content).into_iter().find(|op| op.op == "m").unwrap().nums;
    let mm = Vec2::new(mark[0], mark[1]) * (25.4 / 72.0);
    assert!(mm.dist(Vec2::new(20.0, 7.0)) < 0.01, "{mm:?}");
}

/// The `margins` of a plot bound every layout it lists, not only the current one.
#[test]
fn plot_margins_place_the_origin_of_every_listed_layout() {
    let mut d = Drawing::new_metric();
    for name in ["Layout1", "Layout2"] {
        add_line(&mut d, &Space::Paper(name.into()), "0", (0.0, 0.0), (50.0, 0.0));
    }
    let o = raw(json!({"layouts": ["Layout1", "Layout2"], "margins": [20, 7, 5, 5]}));
    for current in [Space::Model, Space::Paper("Layout1".into())] {
        let doc = read(&plot(&d, &current, &o).unwrap());
        assert_eq!(doc.pages.len(), 2);
        for page in &doc.pages {
            let mark = pdf_read::drawn(&page.content).into_iter().find(|op| op.op == "m").unwrap().nums;
            let mm = Vec2::new(mark[0], mark[1]) * (25.4 / 72.0);
            assert!(mm.dist(Vec2::new(20.0, 7.0)) < 0.01, "{current:?}: {mm:?}");
        }
    }
}

#[test]
fn layout_offsets_follow_the_device_axes_in_the_finished_pdf() {
    let space = Space::Paper("Layout1".into());
    for (w, h) in [(210.0, 297.0), (297.0, 210.0)] {
        for rotation in 0..4 {
            let quarter = matches!(rotation, 1 | 3);
            for [x, y] in [[7.0, 13.0], [-7.0, -13.0], [0.0, 0.0]] {
                let mut d = Drawing::new_metric();
                add_line(&mut d, &space, "0", (32.0, 41.0), (69.0, 41.0));
                let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
                (page.width_mm, page.height_mm) = (210.0, 297.0);
                page.landscape = quarter != (w > h);
                page.file_paper = Some((w, h, rotation));
                page.plot_offset = [x, y];
                page.margins_mm = [0.0; 4];
                let doc = read(&plot(&d, &space, &raw(json!({}))).unwrap());
                let mark = pdf_read::drawn(&doc.pages[0].content).into_iter().find(|op| op.op == "m").unwrap().nums;
                let (mut a, mut b) = if quarter { (32.0 + y, 41.0 + x) } else { (32.0 + x, 41.0 + y) };
                if rotation >= 2 {
                    a = (if quarter { h } else { w }) - a;
                    b = (if quarter { w } else { h }) - b;
                }
                let mm = Vec2::new(mark[0], mark[1]) * (25.4 / 72.0);
                assert!(mm.dist(Vec2::new(a, b)) < 0.01, "{w}x{h}, rotation {rotation}, offset {x},{y}: {mm:?}, expected {a},{b}");
            }
        }
    }
}

#[test]
fn layout_offsets_stay_in_mm_and_move_links_on_each_page() {
    let mut d = Drawing::new_metric();
    let mut links = vec![];
    for (name, metric, scale) in [("Layout1", true, 2.0), ("Layout2", false, 1.0)] {
        let space = Space::Paper(name.into());
        let page = &mut d.layouts.iter_mut().find(|l| l.name == name).unwrap().page;
        page.landscape = false;
        page.paper = "A4".into();
        page.paper_mm = Some(metric);
        page.scale = scale;
        page.plot_offset = [7.0, 13.0];
        page.margins_mm = [0.0; 4];
        add_line(&mut d, &space, "0", (2.0, 3.0), (4.0, 3.0));
        let text = cadcraft_doc::Text {
            insert: Vec3::new(2.0, 3.0, 0.0),
            align_pt: None,
            height: 0.5,
            value: "A".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        };
        let h = d.add(&space, Common::default(), EntityKind::Text(text)).unwrap();
        links.push(json!({"handle": h.hex(), "url": "https://example.com/plan"}));
    }
    let opts = raw(json!({"layouts": ["Layout1", "Layout2"], "links": links, "center": true, "offset": [20, 30]}));
    let book = read(&plot(&d, &Space::Model, &opts).unwrap());
    assert_eq!(book.pages.len(), 2);
    for (p, (x, y)) in book.pages.iter().zip([(11.0, 19.0), (57.8, 89.2)]) {
        let line = pdf_read::drawn(&p.content).into_iter().find(|op| op.op == "m").unwrap().nums;
        let point = Vec2::new(x, y) * (72.0 / 25.4);
        assert!(Vec2::new(line[0], line[1]).dist(point) < 0.03, "{line:?} vs {point:?}");
        let [left, bottom, right, top] = p.links[0].rect;
        assert!(left <= point.x + 1.0 && right >= point.x && bottom <= point.y + 1.0 && top >= point.y - 1.0);
    }
}

#[test]
fn a_layout_prints_at_the_same_offset_after_each_dxf_or_dwg_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    let space = Space::Paper("Layout1".into());
    let mut original = Drawing::new_metric();
    add_line(&mut original, &space, "0", (32.0, 41.0), (69.0, 41.0));
    let page = &mut original.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
    page.landscape = true;
    page.paper = "A4".into();
    (page.width_mm, page.height_mm) = (210.0, 297.0);
    page.plot_offset = [7.0, 13.0];
    page.margins_mm = [0.0; 4];
    let dwg = !cfg!(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")));
    for name in ["plan.dxf", "plan.dwg"].into_iter().take(if dwg { 2 } else { 1 }) {
        let mut d = original.clone();
        for _ in 0..2 {
            d = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
            assert_eq!(d.layout("Layout1").unwrap().page.plot_offset, [7.0, 13.0]);
            let doc = read(&plot(&d, &space, &raw(json!({}))).unwrap());
            let mark = pdf_read::drawn(&doc.pages[0].content).into_iter().find(|op| op.op == "m").unwrap().nums;
            assert!((Vec2::new(mark[0], mark[1]) * (25.4 / 72.0)).dist(Vec2::new(45.0, 48.0)) < 0.01, "{name}: {mark:?}");
        }
    }
}
