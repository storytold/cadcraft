//! TABLE row height fitting (#4823): wrapped cell text grows its row (or a merge span's last row)
//! so strokes never draw over neighbouring rows, while rows that already fit keep their height and
//! tables read from files stay unchanged until edited.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Handle, Space, Table, TableCell};
use cadcraft_engine::render;
use serde_json::json;

fn table_of(s: &Session, h: &str) -> Table {
    let h = Handle::parse_hex(h).expect("hex handle");
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Table(t) => t.clone(),
        other => panic!("expected table, got {}", other.type_name()),
    }
}

/// Assert that every drawn stroke of `(row, col)` lies inside its row (or merged row span)
/// vertically, and return how many wrapped lines it laid out into.
fn assert_cell_inside_row(d: &Drawing, t: &Table, row: usize, col: usize) -> usize {
    let g = render::table_geometry(d, t);
    let tx = g.texts.iter().find(|tx| tx.row == row && tx.col == col).expect("rendered cell text");
    let laid = render::layout_table_text(d, tx);
    assert!(!laid.strokes.is_empty(), "cell ({row}, {col}) produced no strokes");
    let rs = t.cells[row][col].merged.map_or(1, |(r, _)| (r as usize).max(1));
    let y_top = t.insert.y - t.row_heights[..row].iter().sum::<f64>();
    let y_bot = y_top - t.row_heights[row..row + rs].iter().sum::<f64>();
    for stroke in &laid.strokes {
        for p in stroke {
            assert!(p.y <= y_top + 1e-6 && p.y >= y_bot - 1e-6, "cell ({row}, {col}) stroke spilled outside row span [{y_bot}..={y_top}]: y={}", p.y);
        }
    }
    laid.lines.len()
}

#[test]
fn wrapped_cells_stay_inside_their_rows_after_table_and_cell_edits() {
    let mut s = Session::new();
    let long = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
    let requested_short = 0.05;
    let r = s
        .execute(
            "table",
            &json!({
                "at": [0, 0],
                "header": ["Item", "Notes"],
                "cells": [[long, "ok"], ["short", "ok"]],
                "colWidth": [2.0, 2.0],
                "rowHeight": requested_short,
            }),
        )
        .unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    let t = table_of(&s, &h);
    assert!(t.row_heights[1] > requested_short, "explicit short rowHeight must grow to fit wrapped text");
    assert!(t.row_heights[1] > t.row_heights[2], "wrapped row must be taller than single-line row");
    assert!(assert_cell_inside_row(s.doc().unwrap(), &t, 1, 0) > 1);
    assert_cell_inside_row(s.doc().unwrap(), &t, 2, 0);

    // Editing row 2 with long wrapped text grows row 2 and leaves row 1's height untouched.
    let row1_before = t.row_heights[1];
    s.execute("table.set", &json!({ "handle": h, "row": 2, "col": 0, "text": long })).unwrap();
    let t2 = table_of(&s, &h);
    assert!(t2.row_heights[2] > t.row_heights[2]);
    assert_eq!(t2.row_heights[1], row1_before);
    assert!(assert_cell_inside_row(s.doc().unwrap(), &t2, 2, 0) > 1);

    // A row whose stored height already fits keeps its height (never shrinks).
    let tall_h = t2.row_heights[2] * 3.0;
    let r_tall = s.execute("table", &json!({ "at": [10, 0], "cells": [["hi"]], "colWidth": 4.0, "rowHeight": tall_h })).unwrap();
    let ht = r_tall["handle"].as_str().unwrap().to_string();
    assert_eq!(table_of(&s, &ht).row_heights[0], tall_h);
    s.execute("table.set", &json!({ "handle": ht, "row": 0, "col": 0, "text": "still short" })).unwrap();
    assert_eq!(table_of(&s, &ht).row_heights[0], tall_h);
}

#[test]
fn narrowing_a_cell_grows_its_row_to_hold_wrapped_strokes() {
    let mut s = Session::new();
    let text = "Alpha beta gamma delta epsilon zeta eta theta";
    let r = s.execute("table", &json!({ "at": [0, 0], "rows": 2, "cols": 3, "colWidth": [2.0, 6.0, 2.0] })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    // Merge columns 0..2 on row 0 (total width 8.0), put text that fits wide, then delete col 1.
    s.execute("table.merge", &json!({ "handle": h, "row": 0, "col": 0, "rows": 1, "cols": 2 })).unwrap();
    s.execute("table.set", &json!({ "handle": h, "row": 0, "col": 0, "text": text })).unwrap();
    let wide = table_of(&s, &h);
    let wide_lines = assert_cell_inside_row(s.doc().unwrap(), &wide, 0, 0);

    s.execute("table.deletecol", &json!({ "handle": h, "col": 1 })).unwrap();
    let narrow = table_of(&s, &h);
    let narrow_lines = assert_cell_inside_row(s.doc().unwrap(), &narrow, 0, 0);
    assert!(narrow_lines > wide_lines, "deleting merged column narrows the cell into more lines");
    assert!(narrow.row_heights[0] > wide.row_heights[0], "row must grow after column narrows");

    // Increasing horizontal margin narrows the wrap width further and grows the row too.
    s.execute("tablestyle.cellstyle", &json!({ "name": "Data", "marginH": 0.6 })).unwrap();
    let tight = table_of(&s, &h);
    assert!(assert_cell_inside_row(s.doc().unwrap(), &tight, 0, 0) >= narrow_lines);
}

#[test]
fn wider_letters_grow_the_rows_that_use_the_text_style() {
    let mut s = Session::new();
    let r = s.execute("table", &json!({ "at": [0, 0], "cells": [["Alpha beta gamma delta epsilon zeta"]], "colWidth": 4.0 })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    let before = table_of(&s, &h).row_heights[0];
    s.execute("style", &json!({ "name": "Standard", "widthFactor": 2.0 })).unwrap();
    let wider = table_of(&s, &h);
    assert!(wider.row_heights[0] > before);
    assert_cell_inside_row(s.doc().unwrap(), &wider, 0, 0);
}

/// Rows of a table from a file are too short for their text, so a row that is measured grows.
#[test]
fn only_the_rows_an_edit_reaches_are_measured() {
    let short_rows = |styles: [&str; 2], merged: Option<(u32, u32)>| {
        let text = "Alpha beta gamma delta epsilon zeta";
        let cell = |merged| TableCell { text: text.into(), merged, ..Default::default() };
        let mut s = Session::new();
        s.execute("style", &json!({ "name": "Notes", "current": false })).unwrap();
        s.execute("tablestyle.cellstyle", &json!({ "name": "Note", "textStyle": "Notes" })).unwrap();
        let t = Table {
            col_widths: vec![2.0, 2.0],
            row_heights: vec![0.05; 3],
            row_styles: styles.map(String::from).to_vec(),
            cells: vec![vec![cell(merged), cell(None)], vec![cell(None), cell(None)], vec![cell(None), cell(None)]],
            title: false,
            header: true,
            ..Default::default()
        };
        let h = s.add_entity(EntityKind::Table(t)).unwrap().hex();
        (s, h)
    };
    let grown = |s: &Session, h: &str| table_of(s, h).row_heights.iter().map(|v| *v > 0.05).collect::<Vec<_>>();

    // A text style: the rows with a cell that uses it.
    let (mut s, h) = short_rows(["", "Note"], None);
    s.execute("style", &json!({ "name": "Notes", "widthFactor": 2.0 })).unwrap();
    assert_eq!(grown(&s, &h), [false, true, false]);

    // Without its header row, the next row takes the header's style.
    let (mut s, h) = short_rows(["", ""], None);
    s.execute("table.deleterow", &json!({ "handle": h, "row": 0 })).unwrap();
    assert_eq!(grown(&s, &h), [true, false]);

    // A merge that absorbs another leaves the other's text in one cell, in its own row.
    let (mut s, h) = short_rows(["", ""], Some((2, 1)));
    s.execute("table.merge", &json!({ "handle": h, "row": 1, "col": 0, "rows": 1, "cols": 2 })).unwrap();
    assert_eq!(grown(&s, &h), [true, true, false]);

    // Style edits that give no text another height: a colour, a style no cell uses, the parts of
    // new tables. A wider margin reaches the rows of its own cell style.
    let (mut s, h) = short_rows(["", "Note"], None);
    s.execute("tablestyle.cellstyle", &json!({ "name": "Note", "textColor": 1 })).unwrap();
    s.execute("tablestyle.cellstyle", &json!({ "name": "Unused", "marginV": 0.5 })).unwrap();
    s.execute("tablestyle", &json!({ "name": "Standard", "title": false, "cellStyle": { "name": "Data", "fill": 2 } })).unwrap();
    assert_eq!(grown(&s, &h), [false, false, false]);
    s.execute("tablestyle", &json!({ "name": "Standard", "cellStyle": { "name": "Note", "marginV": 0.5 } })).unwrap();
    assert_eq!(grown(&s, &h), [false, true, false]);
}

#[test]
fn a_typed_cell_style_edit_reaches_the_tables() {
    let mut s = Session::new();
    let r = s.execute("table", &json!({ "at": [0, 0], "cells": [["2", ""]], "colWidth": 2.0 })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    s.execute("table.set", &json!({ "handle": h, "row": 0, "col": 1, "text": "=A1/4" })).unwrap();
    let before = table_of(&s, &h);
    for line in ["tablestyle.cellstyle", "Data", "fOrmat", "Percent", "Height", "1", "eXit"] {
        s.cmdline(line).unwrap();
    }
    let after = table_of(&s, &h);
    assert_ne!(after.cells[0][1].text, before.cells[0][1].text, "the formula shows the new format");
    assert!(after.row_heights[0] > before.row_heights[0]);
    assert_cell_inside_row(s.doc().unwrap(), &after, 0, 0);
}

/// A DXF can hold a merge of any size.
#[test]
fn unmerging_a_cell_that_spans_more_rows_than_the_table_has_stays_in_the_table() {
    let mut s = Session::new();
    let cell = TableCell { text: "A".into(), merged: Some((u32::MAX, u32::MAX)), ..Default::default() };
    let t = Table { col_widths: vec![2.0], row_heights: vec![1.0, 1.0], cells: vec![vec![cell], vec![TableCell::default()]], ..Default::default() };
    let h = s.add_entity(EntityKind::Table(t)).unwrap().hex();
    s.execute("table.unmerge", &json!({ "handle": h, "row": 1, "col": 0 })).unwrap();
    let t = table_of(&s, &h);
    assert_eq!((t.cells[0][0].merged, t.row_heights.len()), (None, 2));
}

#[test]
fn text_with_a_height_of_its_own_stays_inside_the_row_at_every_alignment() {
    for align in [2, 5, 8] {
        let mut s = Session::new();
        s.execute("tablestyle.cellstyle", &json!({ "name": "Data", "align": align })).unwrap();
        let r = s.execute("table", &json!({ "at": [0, 0], "cells": [["\\H6x;AB"]], "colWidth": 20.0, "rowHeight": 0.05 })).unwrap();
        let t = table_of(&s, r["handle"].as_str().unwrap());
        assert_eq!(assert_cell_inside_row(s.doc().unwrap(), &t, 0, 0), 1);
    }
}

#[test]
fn merged_cell_adds_missing_height_to_its_last_row() {
    let mut s = Session::new();
    let long = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi";
    let r = s.execute("table", &json!({ "at": [0, 0], "rows": 3, "cols": 2, "colWidth": 2.0 })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    let before = table_of(&s, &h).row_heights;
    s.execute("table.merge", &json!({ "handle": h, "row": 0, "col": 0, "rows": 2, "cols": 1 })).unwrap();
    s.execute("table.set", &json!({ "handle": h, "row": 0, "col": 0, "text": long })).unwrap();
    let after = table_of(&s, &h);
    assert_eq!(after.row_heights[0], before[0], "first row of the merge span stays unchanged");
    assert!(after.row_heights[1] > before[1], "missing height is added to the span's last row");
    assert_eq!(after.row_heights[2], before[2], "unrelated row stays unchanged");
    assert!(assert_cell_inside_row(s.doc().unwrap(), &after, 0, 0) > 2);
}

#[test]
fn undo_restores_row_heights_in_one_step() {
    let mut s = Session::new();
    let long = "Alpha beta gamma delta epsilon zeta eta theta iota kappa";
    let r = s.execute("table", &json!({ "at": [0, 0], "cells": [["short", "x"]], "colWidth": 2.0 })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    let before = table_of(&s, &h).row_heights;

    s.execute("table.set", &json!({ "handle": h, "row": 0, "col": 0, "text": long })).unwrap();
    let grown = table_of(&s, &h).row_heights;
    assert!(grown[0] > before[0]);

    s.undo().unwrap();
    let undone = table_of(&s, &h);
    assert_eq!(undone.row_heights, before, "one undo restores the previous row heights");
    assert_eq!(undone.cells[0][0].text, "short");
}

#[test]
fn opened_table_with_short_rows_stays_unchanged_until_edited() {
    let long = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
    let short_h = 0.05;
    let raw = Table {
        col_widths: vec![2.0, 2.0],
        row_heights: vec![short_h, short_h],
        cells: vec![
            vec![TableCell { text: long.into(), ..Default::default() }, TableCell::default()],
            vec![TableCell { text: long.into(), ..Default::default() }, TableCell::default()],
        ],
        ..Default::default()
    };
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Table(raw)).unwrap();
    let bytes = cadcraft_io::write(&d, "short_rows.dxf").unwrap();
    let reopened = cadcraft_io::read(&bytes, "short_rows.dxf").unwrap();
    let handle = reopened.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle.hex();

    let mut s = Session::new();
    s.open_drawing(reopened, "short_rows.dxf", None);
    let opened = table_of(&s, &handle);
    assert!((opened.row_heights[0] - short_h).abs() < 1e-6 && (opened.row_heights[1] - short_h).abs() < 1e-6);

    // Editing only row 1 grows row 1 to hold its strokes while leaving row 0 as read.
    s.execute("table.set", &json!({ "handle": handle, "row": 1, "col": 0, "text": format!("{long} extra") })).unwrap();
    let after = table_of(&s, &handle);
    assert!((after.row_heights[0] - short_h).abs() < 1e-6, "unedited row stays as read from file");
    assert!(after.row_heights[1] > short_h, "edited row grows to fit its text");
    assert!(assert_cell_inside_row(s.doc().unwrap(), &after, 1, 0) > 1);
}
