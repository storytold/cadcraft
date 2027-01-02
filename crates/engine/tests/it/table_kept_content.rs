//! Rows and columns put in and taken out of a table read with a content object (TABLECONTENT, the
//! second copy of its cells): what the object has for a cell, a block here, must not be saved in
//! another cell (#5217).
#![cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Common, Drawing, EntityKind, Handle, RawTag, Space, Table, TableCell};
use serde_json::{Value, json};

fn again(d: &Drawing, name: &str) -> Drawing {
    cadcraft_io::dwg_worker::allow_in_process();
    cadcraft_io::read(&cadcraft_io::write(d, name).unwrap(), name).unwrap()
}

/// A session with a table of three rows and columns, the cells with nothing but the block DOOR in
/// the middle one, and the table's handle.
fn session() -> (Session, String) {
    let mut d = Drawing::new_imperial();
    let cell = |text: &str| TableCell { text: text.into(), ..TableCell::default() };
    let rows = [["a", "b", "c"], ["d", "e", "f"], ["g", "h", "i"]];
    let table = Table {
        title: false,
        header: false,
        row_heights: vec![0.5; 3],
        col_widths: vec![2.0; 3],
        cells: rows.iter().map(|row| row.iter().map(|text| cell(text)).collect()).collect(),
        ..Table::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
    d.blocks.insert("DOOR".into(), Arc::new(Block::new("DOOR")));
    // A table has the object once it was in a DWG.
    let mut d = again(&d, "table.dwg");
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    d.modify_entity(h, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            (t.cells[1][1], t.cells[2][1]) = Default::default();
        }
    })
    .unwrap();
    let d = with_block(again(&d, "table.dxf"));
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle.hex();
    let mut s = Session::new();
    s.open_drawing(d, "table", None);
    assert_eq!(blocks(&s), Some(vec![4]));
    (s, h)
}

/// The drawing with the block DOOR in the first cell with nothing in the content object, saved and
/// opened again.
fn with_block(mut d: Drawing) -> Drawing {
    let f = Arc::make_mut(&mut d.foreign);
    let content = f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").expect("a content object");
    let empty = content.tags.iter().position(|t| t.code == 95 && t.value == "0").unwrap();
    let block = [
        (95, "1"),
        (302, "CONTENT"),
        (1, "CELLCONTENT_BEGIN"),
        (90, "4"),
        (340, "F0002"),
        (91, "0"),
        (309, "CELLCONTENT_END"),
        (1, "FORMATTEDCELLCONTENT_BEGIN"),
        (170, "0"),
        (309, "FORMATTEDCELLCONTENT_END"),
    ];
    content.tags.splice(empty..=empty, block.map(|(code, v)| RawTag { code, value: v.into() }));
    f.targets.insert(Handle(0xF0002), ("BLOCK_RECORD".into(), "DOOR".into()));
    again(&d, "table.dxf")
}

/// The cells, row by row, with a block in the content object the drawing is saved with; `None`: it
/// is saved without the object.
fn blocks(s: &Session) -> Option<Vec<usize>> {
    let d = again(s.doc().unwrap(), "saved.dxf");
    let content = d.foreign.objects.iter().find(|o| o.kind == "TABLECONTENT")?;
    let mut cells = 0;
    let mut out = Vec::new();
    for w in content.tags.windows(2) {
        cells += usize::from(w[0].code == 300 && w[0].value == "CELL");
        if w[0].value == "CELLCONTENT_BEGIN" && w[1].code == 90 && w[1].value == "4" {
            out.push(cells - 1);
        }
    }
    Some(out)
}

fn run(s: &mut Session, command: &str, h: &str, mut p: Value) {
    p["handle"] = json!(h);
    s.execute(command, &p).unwrap_or_else(|e| panic!("{command}: {e:?}"));
}

#[test]
fn a_block_does_not_move_to_another_cell_with_the_rows_or_columns() {
    // The row or column with the block goes and another one comes at the end: as many as before,
    // and the cell that is now in its place shows no text either.
    for (delete, insert, at) in [("table.deleterow", "table.insertrow", "row"), ("table.deletecol", "table.insertcol", "col")] {
        let (mut s, h) = session();
        run(&mut s, delete, &h, json!({ at: 1 }));
        assert_eq!(blocks(&s), None, "{delete}");
        run(&mut s, insert, &h, json!({}));
        assert_eq!(blocks(&s), Some(vec![]), "{delete}, {insert}");
        // Undone, everything is where it was.
        for _ in 0..2 {
            s.execute("undo", &json!({})).unwrap();
        }
        assert_eq!(blocks(&s), Some(vec![4]), "{delete}, undone");
    }
}

#[test]
fn a_row_or_column_put_in_and_taken_out_again_changes_nothing() {
    for (insert, delete, at) in [("table.insertrow", "table.deleterow", "row"), ("table.insertcol", "table.deletecol", "col")] {
        for place in 0..=3 {
            let (mut s, h) = session();
            run(&mut s, insert, &h, json!({ at: place }));
            assert_eq!(blocks(&s), None, "{insert} {place}");
            run(&mut s, delete, &h, json!({ at: place }));
            assert_eq!(blocks(&s), Some(vec![4]), "{insert} {place}, {delete}");
        }
        // The new one stays and the first one goes: the others are where they were.
        let (mut s, h) = session();
        run(&mut s, insert, &h, json!({ at: 0 }));
        run(&mut s, delete, &h, json!({ at: 1 }));
        assert_eq!(blocks(&s), Some(vec![4]), "{insert}");
    }
}

#[test]
fn a_block_stays_when_another_row_or_column_is_replaced() {
    for (delete, insert, at) in [("table.deleterow", "table.insertrow", "row"), ("table.deletecol", "table.insertcol", "col")] {
        let (mut s, h) = session();
        run(&mut s, delete, &h, json!({ at: 2 }));
        run(&mut s, insert, &h, json!({}));
        assert_eq!(blocks(&s), Some(vec![4]), "{insert}");
        // A DWG has it too.
        let mut again_dwg = Session::new();
        again_dwg.open_drawing(again(s.doc().unwrap(), "saved.dwg"), "saved", None);
        assert_eq!(blocks(&again_dwg), Some(vec![4]), "{insert}, DWG");
    }
}

/// One in the same place that reads the same is still another one: its cells never had the block.
#[test]
fn a_new_row_with_the_texts_of_the_old_one_has_no_block() {
    let (mut s, h) = session();
    run(&mut s, "table.deleterow", &h, json!({ "row": 1 }));
    run(&mut s, "table.insertrow", &h, json!({ "row": 1 }));
    for (col, text) in [(0, "d"), (2, "f")] {
        run(&mut s, "table.set", &h, json!({ "row": 1, "col": col, "text": text }));
    }
    assert_eq!(blocks(&s), Some(vec![]));
}

/// [`session`] with the table in the block PART, which is inserted once; also the insert's handle.
fn session_with_part() -> (Session, String, String) {
    session_with_part_at(0.0)
}

/// [`session_with_part`] with the block's base point at `x` on the X axis.
fn session_with_part_at(x: f64) -> (Session, String, String) {
    let (s, h) = session();
    let mut d = s.doc().unwrap().clone();
    let table = (*d.remove_entity(Handle::parse_hex(&h).unwrap()).unwrap()).clone();
    let mut part = Block::new("PART");
    part.base.x = x;
    part.entities.push(table);
    d.blocks.insert("PART".into(), Arc::new(part));
    let d = again(&d, "part.dxf");
    let h = d.block("PART").unwrap().entities.iter().next().unwrap().handle.hex();
    let mut s = Session::new();
    s.open_drawing(d, "part", None);
    let insert = s.execute("insert", &json!({ "name": "PART", "at": [0, 0] })).unwrap()["handle"].as_str().unwrap().to_string();
    assert_eq!(blocks(&s), Some(vec![4]));
    (s, h, insert)
}

fn move_rows(s: &mut Session, h: &str) {
    run(s, "table.deleterow", h, json!({ "row": 1 }));
    run(s, "table.insertrow", h, json!({}));
}

/// REFEDIT works on copies with handles of their own, which go back into the block.
#[test]
fn rows_moved_in_an_edited_reference_take_no_block_along() {
    let (mut s, _, insert) = session_with_part();
    let r = s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let copy = r["working"][0].as_str().unwrap().to_string();
    move_rows(&mut s, &copy);
    s.execute("refclose", &json!({ "save": true })).unwrap();
    assert_eq!(blocks(&s), Some(vec![]));
    // Without a change of the rows the object stays.
    let (mut s, _, insert) = session_with_part();
    let r = s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let copy = r["working"][0].as_str().unwrap().to_string();
    run(&mut s, "table.set", &copy, json!({ "row": 0, "col": 0, "text": "new" }));
    s.execute("refclose", &json!({ "save": true })).unwrap();
    assert_eq!(blocks(&s), Some(vec![4]));
}

/// The block that was opened stays as it was when its changed content is saved as another one.
#[test]
fn a_block_saved_under_another_name_leaves_the_first_ones_table_alone() {
    let (mut s, h, _) = session_with_part();
    s.execute("bedit", &json!({ "name": "PART" })).unwrap();
    move_rows(&mut s, &h);
    s.execute("bsaveas", &json!({ "name": "PART2" })).unwrap();
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(blocks(&s), Some(vec![4]));
    // Saved in the block itself, its rows have moved.
    s.execute("bedit", &json!({ "name": "PART" })).unwrap();
    move_rows(&mut s, &h);
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert_eq!(blocks(&s), Some(vec![]));
}

/// The new row reads as the old one did, so the table looks unchanged, and it was moved to the
/// block's base point and back.
#[test]
fn a_block_with_a_base_point_keeps_the_moved_rows_of_its_table() {
    let (mut s, h, _) = session_with_part_at(1.0);
    s.execute("bedit", &json!({ "name": "PART" })).unwrap();
    run(&mut s, "table.deleterow", &h, json!({ "row": 1 }));
    run(&mut s, "table.insertrow", &h, json!({ "row": 1 }));
    for (col, text) in [(0, "d"), (2, "f")] {
        run(&mut s, "table.set", &h, json!({ "row": 1, "col": col, "text": text }));
    }
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert_eq!(blocks(&s), Some(vec![]));
}

/// A linked file with a row less and then one more again: the last row is another one.
#[test]
fn a_row_that_comes_back_with_a_data_link_has_no_block() {
    let dir = std::env::temp_dir().join(format!("cadcraft-kept-content-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cells.csv");
    let link = |s: &mut Session, h: &str, text: &str| {
        std::fs::write(&path, text).unwrap();
        run(s, "datalink", h, json!({ "path": path.to_str().unwrap(), "startRow": 0 }));
    };
    let (mut s, h) = session();
    link(&mut s, &h, "a,b,c\nd,,f\ng,h,i\n");
    assert_eq!(blocks(&s), Some(vec![4]));
    link(&mut s, &h, "a,b,c\n");
    link(&mut s, &h, "a,b,c\nd,,f\ng,h,i\n");
    assert_eq!(blocks(&s), Some(vec![]));
    let (mut s, h) = session();
    link(&mut s, &h, "a\nd\ng\n");
    link(&mut s, &h, "a,b,c\nd,,f\ng,h,i\n");
    assert_eq!(blocks(&s), Some(vec![]));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The user is told before the file is replaced and after, and not for a row that was deleted (#5239).
#[test]
fn a_save_that_leaves_out_a_block_of_a_table_says_so() {
    use cadcraft_engine::cmd::file::{left_out_message, loss_on_save, set_dwg_compat_lost, set_dxf_compat_lost};
    set_dwg_compat_lost(cadcraft_io::dwg_compat_lost);
    set_dxf_compat_lost(cadcraft_io::dxf_compat_lost);
    let (mut s, h) = session();
    for path in ["plan.dwg", "plan.dxf"] {
        assert!(loss_on_save(&s, path).is_empty() && left_out_message(s.doc().unwrap(), path).is_none(), "{path}");
    }
    run(&mut s, "table.insertrow", &h, json!({}));
    for (path, format) in [("plan.dwg", "DWG"), ("plan.dxf", "DXF")] {
        assert_eq!(loss_on_save(&s, path).into_iter().collect::<Vec<_>>(), [("table block".to_string(), 1)], "{path}");
        let said = left_out_message(s.doc().unwrap(), path).unwrap();
        assert!(said.contains(format) && said.contains("1 table block") && !said.contains("keep"), "{said}");
    }
    run(&mut s, "table.deleterow", &h, json!({ "row": 1 }));
    assert!(loss_on_save(&s, "plan.dwg").is_empty() && loss_on_save(&s, "plan.dxf").is_empty());
}

/// Two rows with a block each: without the one, the other's is lost, as many either way.
#[test]
fn the_block_of_another_cell_is_another_loss() {
    use cadcraft_engine::cmd::file::{save_loss, set_dxf_compat_lost, set_table_cells_lost};
    set_dxf_compat_lost(cadcraft_io::dxf_compat_lost);
    set_table_cells_lost(cadcraft_io::table_cells_lost);
    let (s, h) = session();
    let mut s = {
        let mut both = Session::new();
        both.open_drawing(with_block(s.doc().unwrap().clone()), "table", Some("plan.dxf".into()));
        both
    };
    assert_eq!(blocks(&s), Some(vec![4, 7]));
    let mut without = |row: usize| {
        run(&mut s, "table.deleterow", &h, json!({ "row": row }));
        let loss = save_loss(&s).unwrap();
        s.execute("undo", &json!({})).unwrap();
        loss
    };
    let (first, second) = (without(1), without(2));
    assert_eq!((first.lost.get("table block"), &first.lost), (Some(&1), &second.lost));
    assert_ne!(first, second);
    assert_eq!(first, without(1));
}

/// The next cell shows what the first of merged cells had when that one's row or column goes.
#[test]
fn a_block_of_merged_cells_is_reported_when_their_first_row_or_column_goes() {
    use cadcraft_engine::cmd::file::{loss_on_save, set_dxf_compat_lost};
    set_dxf_compat_lost(cadcraft_io::dxf_compat_lost);
    let first_block = |s: &Session| loss_on_save(s, "plan.dxf").get("table block").copied();
    for (delete, insert, at) in [("table.deleterow", "table.insertrow", "row"), ("table.deletecol", "table.insertcol", "col")] {
        let (mut s, h) = session();
        run(&mut s, "table.merge", &h, json!({ "row": 1, "col": 1, "rows": 2, "cols": 2 }));
        let d = again(s.doc().unwrap(), "merged.dxf");
        let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle.hex();
        let mut s = Session::new();
        s.open_drawing(d, "merged", None);
        assert_eq!((blocks(&s), first_block(&s)), (Some(vec![4]), None));
        run(&mut s, delete, &h, json!({ at: 1 }));
        assert_eq!(first_block(&s), Some(1), "{delete}");
        // As many as before, with the cell that took over where it was.
        run(&mut s, insert, &h, json!({ at: 1 }));
        assert_eq!((blocks(&s), first_block(&s)), (Some(vec![]), Some(1)), "{delete}, {insert}");
        // The merged cells go altogether.
        run(&mut s, delete, &h, json!({ at: 2 }));
        assert_eq!(first_block(&s), None, "{delete} of the rest");
    }
}

/// The block being edited in place is saved as it was before.
#[test]
fn a_table_edited_in_place_is_reported_once_it_is_in_the_block() {
    use cadcraft_engine::cmd::file::{loss_on_save, set_dxf_compat_lost};
    set_dxf_compat_lost(cadcraft_io::dxf_compat_lost);
    let (mut s, _, insert) = session_with_part();
    let r = s.execute("refedit", &json!({ "handle": insert })).unwrap();
    let copy = r["working"][0].as_str().unwrap().to_string();
    run(&mut s, "table.insertrow", &copy, json!({}));
    assert!(loss_on_save(&s, "plan.dxf").is_empty());
    s.execute("refclose", &json!({ "save": true })).unwrap();
    assert_eq!(loss_on_save(&s, "plan.dxf").get("table block"), Some(&1));
}
