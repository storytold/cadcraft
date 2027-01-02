//! COUNT across model space, layouts and nested blocks; objects like a picked one; COUNTLIST and
//! COUNTTABLE (#563).

use std::sync::Arc;
use std::time::Instant;

use cadcraft_engine::doc::geom::{Vec2, Vec3};
use cadcraft_engine::doc::{Block, CellStyle, Circle, Common, Drawing, Entity, EntityKind, Handle, Insert, Space, TextStyle};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn insert(block: &str, x: f64, cols: u32, rows: u32) -> EntityKind {
    EntityKind::Insert(Insert {
        block: block.into(),
        insert: Vec3::new(x, 0.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols,
        rows,
        col_spacing: 5.0,
        row_spacing: 5.0,
        clip: None,
    })
}

fn circle(x: f64, r: f64) -> EntityKind {
    EntityKind::Circle(Circle { center: Vec3::new(x, 0.0, 0.0), radius: r })
}

/// Define block `name` holding `kinds`.
fn define(s: &mut Session, name: &str, kinds: Vec<EntityKind>) {
    let d = s.doc_mut().unwrap();
    let mut b = Block::new(name);
    for k in kinds {
        let h = d.new_handle();
        b.entities.push(Entity::new(h, k));
    }
    d.blocks.insert(name.into(), Arc::new(b));
}

fn put(s: &mut Session, space: &Space, k: EntityKind) -> Handle {
    s.doc_mut().unwrap().add(space, Common::default(), k).unwrap()
}

fn layout() -> Space {
    Space::Paper("Layout1".into())
}

/// BOLT is a circle; PLATE holds four BOLTs. Model space: two PLATEs and one BOLT; Layout1: one
/// PLATE.
fn plates() -> Session {
    let mut s = Session::new();
    define(&mut s, "BOLT", vec![circle(0.0, 1.0)]);
    define(&mut s, "PLATE", (0..4).map(|i| insert("BOLT", f64::from(i), 1, 1)).collect());
    put(&mut s, &Space::Model, insert("PLATE", 0.0, 1, 1));
    put(&mut s, &Space::Model, insert("PLATE", 50.0, 1, 1));
    put(&mut s, &Space::Model, insert("BOLT", 100.0, 1, 1));
    put(&mut s, &layout(), insert("PLATE", 0.0, 1, 1));
    s
}

#[test]
fn counts_nested_references_in_the_current_space() {
    let mut s = plates();
    let r = s.execute("count", &json!({})).unwrap();
    assert_eq!(r["blocks"], json!({"BOLT": 9, "PLATE": 2}), "{r}");
    assert_eq!(r["nested"], json!({"BOLT": 8}), "{r}");
    assert_eq!(r["message"], "Block references in model space:\n  BOLT: 9 (8 nested)\n  PLATE: 2\n  Total: 11");
    let r = s.execute("count", &json!({"block": "bolt"})).unwrap();
    assert_eq!((r["count"].clone(), r["nested"].clone()), (json!(9), json!(8)), "{r}");
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(3), "both plates and the bolt hold a BOLT: {r}");
    assert_eq!(r["message"], "Block BOLT: 9 in model space (8 nested).");
    // Top-level references only.
    let r = s.execute("count", &json!({"nested": false})).unwrap();
    assert_eq!(r["blocks"], json!({"BOLT": 1, "PLATE": 2}), "{r}");
}

#[test]
fn counts_layouts_and_all_spaces() {
    let mut s = plates();
    let r = s.execute("count", &json!({"space": "layout1"})).unwrap();
    assert_eq!(r["blocks"], json!({"BOLT": 4, "PLATE": 1}), "{r}");
    assert!(r["message"].as_str().unwrap().starts_with("Block references in layout Layout1:"), "{r}");
    let r = s.execute("count", &json!({"space": "all"})).unwrap();
    assert_eq!(r["blocks"], json!({"BOLT": 13, "PLATE": 3}), "{r}");
    assert_eq!(r["spaces"]["Model"], json!({"BOLT": 9, "PLATE": 2}), "{r}");
    assert_eq!(r["spaces"]["Layout1"], json!({"BOLT": 4, "PLATE": 1}), "{r}");
    // COUNTLIST lists every space by default.
    let r = s.execute("countlist", &json!({})).unwrap();
    assert_eq!(r["total"], 16, "{r}");
    assert!(s.execute("count", &json!({"space": "NoSuchLayout"})).is_err());
    assert!(s.execute("count", &json!({"space": 7})).is_err());
}

#[test]
fn counts_minsert_copies_and_selections() {
    let mut s = plates();
    let grid = put(&mut s, &Space::Model, insert("BOLT", 200.0, 3, 2));
    let r = s.execute("count", &json!({"block": "BOLT"})).unwrap();
    assert_eq!(r["count"], 15, "a 3 × 2 MINSERT is six bolts: {r}");
    let r = s.execute("count", &json!({"handles": [grid.hex()]})).unwrap();
    assert_eq!(r["blocks"], json!({"BOLT": 6}), "{r}");
    assert!(r["message"].as_str().unwrap().contains("the selection"), "{r}");
}

#[test]
fn counts_objects_like_a_picked_one_and_highlights_them() {
    let mut s = Session::new();
    let a = put(&mut s, &Space::Model, circle(0.0, 1.0));
    put(&mut s, &Space::Model, circle(10.0, 1.0));
    put(&mut s, &Space::Model, circle(20.0, 1.0));
    put(&mut s, &Space::Model, circle(30.0, 2.0));
    let r = s.execute("count", &json!({"object": a.hex(), "highlight": true})).unwrap();
    assert_eq!(r["count"], 3, "the larger circle is not the same shape: {r}");
    assert_eq!(s.selection().len(), 3);
    assert!(s.execute("count", &json!({"object": "zz"})).is_err());
    assert!(s.execute("count", &json!({"object": "FFFFFF"})).is_err());
}

#[test]
fn count_at_the_command_line() {
    let mut s = plates();
    let plate = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "PLATE")).unwrap().handle;
    s.cmdline("count").unwrap();
    s.input(Input::Pick(vec![plate])).unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("Block PLATE: 2 in model space."));
    assert_eq!(s.selection().len(), 2, "both plates are highlighted");
    s.cmdline("count").unwrap();
    s.cmdline("s").unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("  Total: 16"));
    assert!(s.running.is_none());
}

#[test]
fn counttable_inserts_a_table() {
    let mut s = plates();
    let r = s.execute("counttable", &json!({"at": [0, -20]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Table(t) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a table") };
    let text: Vec<Vec<&str>> = t.cells.iter().map(|row| row.iter().map(|c| c.text.as_str()).collect()).collect();
    assert!(text.contains(&vec!["BOLT", "9"]) && text.contains(&vec!["PLATE", "2"]), "{text:?}");
    s.execute("undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().entity(h).is_none(), "one undo step removes the table");
    assert!(Session::new().execute("counttable", &json!({"at": [0, 0]})).is_err(), "nothing to count");
}

/// Insert a COUNTTABLE of one block and check that every text fits its cell on one line, in a row
/// that is not made for more.
fn assert_counttable_fits(case: &str, drawing: Drawing, name: &str) {
    let mut s = Session::new();
    s.open_drawing(drawing, "Count", None);
    define(&mut s, name, vec![circle(0.0, 1.0)]);
    put(&mut s, &Space::Model, insert(name, 0.0, 40, 30));
    let r = s.execute("counttable", &json!({"at": [0, -20]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Table(t) = &d.entity(h).unwrap().kind else { panic!("not a table") };
    let texts = cadcraft_render::table_geometry(d, t).texts;
    assert_eq!(texts.len(), 5, "the title, two headers, a name and its count: {texts:?}");
    for mut tx in texts {
        let room = std::mem::take(&mut tx.wrap_width);
        let b = cadcraft_render::layout_table_text(d, &tx).bounds;
        let width = b.max.x - b.min.x;
        assert!(width > 0.0 && width <= room, "{case}: {:?} is {width} wide in a cell with room for {room}", tx.text);
        let (row, two_lines) = (t.row_heights[tx.row], 2.0 * tx.height * 5.0 / 3.0);
        assert!(row < two_lines, "{case}: the row of {:?} is {row} high, two lines of it are {two_lines}", tx.text);
    }
}

/// Columns were 2.5 units wide whatever they held, so metric text (2.5 high) printed over the next cell.
#[test]
fn counttable_columns_hold_their_text() {
    for (units, drawing) in [("imperial", Drawing::new_imperial()), ("metric", Drawing::new_metric())] {
        // The title, a header or a block name is the widest text in turn.
        for name in ["A", "TRAFFIC CONE", "TEMPORARY CONCRETE BARRIER", &"LONG NAME ".repeat(20), &"WM".repeat(20)] {
            assert_counttable_fits(units, drawing.clone(), name.trim());
        }
    }
}

/// A Header or Data style can have its own text height and margin, unlike those of the table style.
#[test]
fn counttable_columns_fit_the_header_and_data_styles() {
    for style in [CellStyle::HEADER, CellStyle::DATA] {
        for (height, margin) in [(4.0, 1.0), (1.0, 8.0)] {
            let mut drawing = Drawing::new_metric();
            for st in &mut drawing.table_styles {
                let cs = st.cell_style(style);
                st.set_cell_style(CellStyle { text_height: cs.text_height * height, margin_h: cs.margin_h * margin, ..cs });
            }
            assert_counttable_fits(&format!("{style}, height x {height}, margin x {margin}"), drawing, "TRAFFIC CONE");
        }
    }
}

/// The title can have a text style of its own, with wider letters than the estimate allows for.
#[test]
fn counttable_columns_fit_a_wide_title() {
    let mut drawing = Drawing::new_metric();
    let wide = TextStyle { name: "WIDE".into(), width_factor: 2.0, ..drawing.text_styles[0].clone() };
    drawing.text_styles.push(wide);
    for st in &mut drawing.table_styles {
        let cs = st.cell_style(CellStyle::TITLE);
        st.set_cell_style(CellStyle { text_style: "WIDE".into(), ..cs });
    }
    assert_counttable_fits("wide title", drawing, "A");
}

#[test]
fn counttable_says_how_many_block_names_did_not_fit() {
    // More names than a table has rows for, each referenced once.
    const NAMES: usize = 2_003;
    let mut s = Session::new();
    let refs: Vec<Handle> = (0..NAMES)
        .map(|i| {
            let name = format!("B{i:04}");
            define(&mut s, &name, vec![circle(0.0, 1.0)]);
            put(&mut s, &Space::Model, insert(&name, 0.0, 1, 1))
        })
        .collect();
    let data_rows = |s: &Session, r: &Value| {
        let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        let EntityKind::Table(t) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a table") };
        t.cells.len() - usize::from(t.title) - usize::from(t.header)
    };
    let r = s.execute("counttable", &json!({"at": [0, -20]})).unwrap();
    let rows = data_rows(&s, &r);
    let left_out = NAMES - rows;
    assert!(left_out > 0, "every name fits, so this tests nothing: raise NAMES");
    assert_eq!((&r["rows"], &r["leftOut"]), (&json!(rows), &json!(left_out)));
    assert_eq!(r["selfCheck"]["caps"], json!({ "tableRows": rows }));
    let message = r["message"].as_str().unwrap();
    assert!(message.contains(&format!("{rows} block(s)")) && message.contains(&format!("{left_out} block(s) left out")), "{message}");
    // Exactly as many names as fit: nothing about a limit.
    let fitting: Vec<String> = refs.iter().take(rows).map(|h| h.hex()).collect();
    let r = s.execute("counttable", &json!({"at": [0, -20], "handles": fitting})).unwrap();
    assert_eq!((data_rows(&s, &r), &r["rows"]), (rows, &json!(rows)));
    assert!(r.get("leftOut").is_none());
    assert_eq!(r["selfCheck"]["caps"], json!({}));
    assert!(!r["message"].as_str().unwrap().contains("left out"));
}

/// Self-referencing blocks and a ten-way fan-out twenty levels deep finish at once and never
/// overflow.
#[test]
fn hostile_nesting_is_bounded() {
    let mut s = Session::new();
    define(&mut s, "LOOP", vec![insert("LOOP", 0.0, 1, 1)]);
    for level in 0..20 {
        define(&mut s, &format!("L{level}"), (0..10).map(|i| insert(&format!("L{}", level + 1), f64::from(i), 1000, 1000)).collect());
    }
    put(&mut s, &Space::Model, insert("LOOP", 0.0, 1, 1));
    put(&mut s, &Space::Model, insert("L0", 0.0, u32::MAX, u32::MAX));
    let t = Instant::now();
    let r: Value = s.execute("count", &json!({"space": "all"})).unwrap();
    assert!(t.elapsed().as_secs() < 5);
    assert_eq!(r["blocks"]["L15"], json!(u64::MAX), "counts saturate: {r}");
    assert!(r["blocks"]["LOOP"].as_u64().unwrap() >= 1, "{r}");
    assert!(r["blocks"].get("L16").is_none(), "nesting stops at MAX_BLOCK_DEPTH: {r}");
}

/// What COUNT, COUNT of one block, COUNTLIST and COUNTTABLE answer for `block` in model space.
fn every_count_form(s: &mut Session, block: &str) -> [(&'static str, Value); 4] {
    [("count", json!({})), ("count", json!({"block": block})), ("countlist", json!({})), ("counttable", json!({"at": [0, -20]}))]
        .map(|(cmd, p)| (cmd, s.execute(cmd, &p).unwrap()))
}

/// Every form says its counts are partial, and `selfCheck` names `cap` as the only reason.
fn assert_partial(s: &mut Session, block: &str, cap: &str) {
    for (cmd, r) in every_count_form(s, block) {
        let caps: Vec<&String> = r["selfCheck"]["caps"].as_object().unwrap().keys().collect();
        assert_eq!(caps, [cap], "{cmd}: {}", r["selfCheck"]);
        assert_eq!(r["truncated"].as_bool(), Some(cap == "work"), "{cmd}: {r}");
        let message = r["message"].as_str().unwrap();
        assert!(message.contains("counts are partial"), "{cmd}: {message}");
    }
}

#[test]
fn counts_cut_off_by_the_depth_limit_say_they_are_partial() {
    let mut s = plates();
    for (cmd, r) in every_count_form(&mut s, "BOLT") {
        let message = r["message"].as_str().unwrap();
        assert!(!message.contains("partial"), "{cmd} hit no limit: {message}");
    }
    define(&mut s, "LOOP", vec![insert("LOOP", 0.0, 1, 1)]);
    put(&mut s, &Space::Model, insert("LOOP", 0.0, 1, 1));
    assert_partial(&mut s, "LOOP", "blockDepth");
    // The command line prints only the message.
    s.cmdline("counttable").unwrap();
    s.input(Input::Point(Vec2::new(0.0, -40.0))).unwrap();
    assert!(s.log.last().is_some_and(|l| l.contains("counts are partial")), "{:?}", s.log.last());
}

/// Nothing to report is not the same as nothing there: an array block that holds itself has no
/// name to list.
#[test]
fn an_empty_count_cut_off_by_a_limit_says_it_is_partial() {
    let mut s = Session::new();
    define(&mut s, "*U1", vec![insert("*U1", 0.0, 1, 1)]);
    put(&mut s, &Space::Model, insert("*U1", 0.0, 1, 1));
    for cmd in ["count", "countlist"] {
        let r = s.execute(cmd, &json!({})).unwrap();
        assert!(r["message"].as_str().unwrap().contains("counts are partial"), "{cmd}: {r}");
    }
    let e = s.execute("counttable", &json!({"at": [0, 0]})).unwrap_err().to_string();
    assert!(e.contains("counts are partial"), "{e}");
    // An error is one entry of the command history, which shows one line for each.
    assert!(!e.contains('\n'), "{e:?}");
}

#[test]
fn a_count_by_shape_goes_on_past_the_handles_it_lists() {
    let mut s = Session::new();
    let many = 100_300;
    let first = put(&mut s, &Space::Model, circle(0.0, 1.0));
    for i in 1..many {
        put(&mut s, &Space::Model, circle(f64::from(i), 1.0));
    }
    let r = s.execute("count", &json!({"object": first.hex()})).unwrap();
    assert_eq!(r["count"], many, "{}", r["message"]);
    assert!(r["message"].as_str().unwrap().contains(&many.to_string()), "{}", r["message"]);
    // The list of handles is cut, and the result says at how many.
    let listed = r["handles"].as_array().unwrap().len();
    assert!(listed < usize::try_from(many).unwrap(), "{listed}");
    assert_eq!(r["selfCheck"]["caps"]["handles"], listed, "{}", r["selfCheck"]);
}

#[test]
fn counts_cut_off_by_the_work_limit_say_they_are_partial() {
    let mut s = Session::new();
    // Each reference to WIDE merges its 500 names, so 10,100 of them pass the limit of 5,000,000
    // merges. Each of the four commands does that work again, so this is slower than its neighbours.
    define(&mut s, "WIDE", (0..500).map(|i| insert(&format!("N{i}"), 0.0, 1, 1)).collect());
    define(&mut s, "MANY", (0..10_100).map(|_| insert("WIDE", 0.0, 1, 1)).collect());
    put(&mut s, &Space::Model, insert("MANY", 0.0, 1, 1));
    assert_partial(&mut s, "WIDE", "work");
}

/// #1440: COUNT says which objects it scanned, which it counted, and why the rest were skipped.
#[test]
fn self_check_says_what_count_covered() {
    let mut s = plates();
    put(&mut s, &Space::Model, circle(300.0, 1.0));
    let r = s.execute("count", &json!({})).unwrap();
    let sc = &r["selfCheck"];
    assert_eq!(sc["schema"], 1);
    assert_eq!(sc["found"], 4, "three block references and one circle: {r}");
    assert_eq!(sc["analyzed"], 3);
    assert_eq!(sc["skipped"]["Circle"], json!({ "count": 1, "reason": "not a block reference" }));
    assert_eq!(sc["caps"], json!({}));
    assert_eq!(sc["implausible"], json!([]));

    // Counting the circles compares only circles, and says so.
    let h = put(&mut s, &Space::Model, circle(310.0, 1.0));
    let r = s.execute("count", &json!({"object": h.hex()})).unwrap();
    let sc = &r["selfCheck"];
    assert_eq!((sc["found"].clone(), sc["analyzed"].clone()), (json!(5), json!(2)), "{r}");
    assert_eq!(sc["skipped"]["Block Reference"]["reason"], "a different type");

    // When nested expansion hits the work cap, the cap and its value are reported.
    let mut s = Session::new();
    define(&mut s, "LOOP", vec![insert("LOOP", 0.0, 1, 1)]);
    put(&mut s, &Space::Model, insert("LOOP", 0.0, 1, 1));
    let r: Value = s.execute("count", &json!({"space": "all"})).unwrap();
    assert_eq!(r["selfCheck"]["caps"], json!({ "blockDepth": 16 }), "the infinite LOOP hits the depth cap: {r}");
}

/// Door (dynamic) holds a BOLT. Two references, the first with a visibility state of its own, which
/// moves it to an anonymous block. Returns the session, that reference's handle and the anonymous
/// block's name.
fn changed_door() -> (Session, String, String) {
    let mut s = super::dynamic_block_data::session_with(false);
    define(&mut s, "BOLT", vec![circle(0.0, 1.0)]);
    let changed = s.doc().unwrap().model.handles()[0];
    s.execute("insert", &json!({"name": "Door", "at": [50, 0]})).unwrap();
    let d = s.doc_mut().unwrap();
    let h = d.new_handle();
    let mut door = (**d.blocks.get("Door").unwrap()).clone();
    door.entities.push(Entity::new(h, insert("BOLT", 0.0, 1, 1)));
    d.blocks.insert("Door".into(), Arc::new(door));
    s.execute("blocks.reference.set", &json!({"handle": changed.hex(), "name": "Visibility1", "value": "Closed"})).unwrap();
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(changed).unwrap().kind else { panic!("not a reference") };
    assert!(i.block.starts_with('*'), "the changed reference shows an anonymous block: {}", i.block);
    let anonymous = i.block.clone();
    (s, changed.hex(), anonymous)
}

#[test]
fn a_changed_dynamic_block_reference_counts_as_its_block() {
    let (mut s, changed, anonymous) = changed_door();
    let r = s.execute("count", &json!({})).unwrap();
    assert_eq!(r["blocks"], json!({"BOLT": 2, "Door": 2}), "both doors, and the bolt in each once: {r}");
    assert_eq!(r["spaces"]["Model"], r["blocks"], "{r}");
    // Asked for by name, by the name of the changed reference's anonymous block, and by picking
    // the changed reference.
    for p in [json!({"block": "door"}), json!({"block": anonymous}), json!({"object": changed})] {
        let r = s.execute("count", &p).unwrap();
        assert_eq!((r["block"].clone(), r["count"].clone()), (json!("Door"), json!(2)), "{p}: {r}");
        let hs = r["handles"].as_array().unwrap();
        assert!(hs.len() == 2 && hs.contains(&json!(changed)), "{p}: {r}");
    }
}

#[test]
fn a_changed_dynamic_block_reference_nested_in_a_block_counts_as_its_block() {
    let (mut s, changed, _) = changed_door();
    s.execute("block", &json!({"name": "Room", "base": [0, 0], "handles": [changed]})).unwrap();
    let r = s.execute("count", &json!({})).unwrap();
    assert_eq!(r["blocks"], json!({"BOLT": 2, "Door": 2, "Room": 1}), "{r}");
    assert_eq!(r["nested"], json!({"BOLT": 2, "Door": 1}), "{r}");
    let r = s.execute("count", &json!({"block": "Door"})).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(2), "the room holds a door: {r}");
}
