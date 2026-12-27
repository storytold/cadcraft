//! A table read with a content object (TABLECONTENT, the second copy of its cells) and edited
//! since: the object is saved with the cells the table has now (#5217).

use cadcraft_doc::foreign::ForeignObject;
use cadcraft_doc::{Common, Drawing, EntityKind, RawTag, Space, Table, TableCell};

fn cell(text: &str) -> TableCell {
    TableCell { text: text.into(), ..TableCell::default() }
}

/// A drawing with the table alpha, beta / gamma, delta, as it is once saved as DWG and reopened:
/// the table has a content object from then on.
fn reopened() -> Drawing {
    let mut d = Drawing::new_imperial();
    let table = Table {
        title: false,
        header: false,
        row_heights: vec![0.4; 2],
        col_widths: vec![2.0; 2],
        cells: vec![vec![cell("alpha"), cell("beta")], vec![cell("gamma"), cell("delta")]],
        ..Table::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
    let d = again(&d, "table.dwg");
    assert_eq!(contents(&d), [["alpha"], ["beta"], ["gamma"], ["delta"]]);
    d
}

/// The drawing saved as `name` and opened again.
fn again(d: &Drawing, name: &str) -> Drawing {
    cadcraft_io::dwg_worker::allow_in_process();
    cadcraft_io::read(&cadcraft_io::write(d, name).unwrap(), name).unwrap()
}

/// The drawing saved as DXF, which holds the content object as it is written, and opened again.
fn saved(d: &Drawing) -> Drawing {
    again(d, "saved.dxf")
}

fn table(d: &Drawing) -> &Table {
    let table = d.model.iter().find_map(|e| if let EntityKind::Table(t) = &e.kind { Some(t) } else { None });
    table.unwrap()
}

fn texts(d: &Drawing) -> Vec<&str> {
    table(d).cells.iter().flatten().map(|c| c.text.as_str()).collect()
}

fn edit(d: &mut Drawing, f: impl FnOnce(&mut Table)) {
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    d.modify_entity(h, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            f(t);
        }
    })
    .unwrap();
}

fn object<'a>(d: &'a Drawing, kind: &str) -> Option<&'a ForeignObject> {
    d.foreign.objects.iter().find(|o| o.kind == kind)
}

fn content(d: &Drawing) -> &[RawTag] {
    &object(d, "TABLECONTENT").expect("a content object").tags
}

/// The texts in each cell of the content object.
fn contents(d: &Drawing) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut value = None;
    for t in content(d) {
        match (t.code, t.value.as_str()) {
            (300, "CELL") => out.push(Vec::new()),
            (300, "VALUE") => value = Some(String::new()),
            (1 | 2, text) => value.iter_mut().for_each(|v| v.push_str(text)),
            (304, _) => out.last_mut().unwrap().extend(value.take()),
            _ => {}
        }
    }
    out
}

/// The values of group `code` that come right before the end mark `end`.
fn before(d: &Drawing, code: i32, end: &str) -> Vec<f64> {
    let at = |w: &[RawTag]| (w[1].code == 309 && w[1].value == end && w[0].code == code).then(|| w[0].value.parse().unwrap());
    content(d).windows(2).filter_map(at).collect()
}

/// The drawing with the groups `from` of the content object, found once, put as `to`.
fn with_groups(mut d: Drawing, from: &[(i32, &str)], to: &[(i32, &str)]) -> Drawing {
    let tags = |g: &[(i32, &str)]| g.iter().map(|(c, v)| RawTag { code: *c, value: (*v).into() }).collect::<Vec<_>>();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let o = f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap();
    let from = tags(from);
    let at: Vec<usize> = o.tags.windows(from.len()).enumerate().filter(|(_, w)| *w == from).map(|(i, _)| i).collect();
    assert_eq!(at.len(), 1, "{from:?}");
    o.tags.splice(at[0]..at[0] + from.len(), tags(to));
    d
}

#[test]
fn an_edited_text_is_the_text_of_the_content_object() {
    let mut d = reopened();
    edit(&mut d, |t| t.cells[0][1].text = "NEW".into());
    assert_eq!(contents(&saved(&d)), [["alpha"], ["NEW"], ["gamma"], ["delta"]]);
    // Saved again without reopening, and after another edit.
    edit(&mut d, |t| t.cells[1][0].text = "C".into());
    let back = saved(&d);
    assert_eq!(contents(&back), [["alpha"], ["NEW"], ["C"], ["delta"]]);
    assert_eq!(texts(&back), ["alpha", "NEW", "C", "delta"]);
    // The same through a DWG, whichever way it keeps the content.
    assert_eq!(contents(&again(&d, "table.dwg")), [["alpha"], ["NEW"], ["C"], ["delta"]]);
}

#[test]
fn a_cleared_cell_has_no_content_and_a_filled_one_has() {
    let mut d = reopened();
    edit(&mut d, |t| t.cells[0][0].text.clear());
    let mut back = saved(&d);
    assert_eq!(contents(&back), [vec![], vec!["beta"], vec!["gamma"], vec!["delta"]]);
    assert_eq!(texts(&back), ["", "beta", "gamma", "delta"]);
    edit(&mut back, |t| t.cells[0][0].text = "again".into());
    assert_eq!(contents(&saved(&back)), [["again"], ["beta"], ["gamma"], ["delta"]]);
}

#[test]
fn a_table_left_as_it_was_keeps_its_content_object_as_read() {
    let d = reopened();
    let was = content(&d).to_vec();
    let same = |d: &Drawing| {
        let now = saved(d);
        let (was, now): (Vec<_>, Vec<_>) =
            (was.iter().filter(|t| t.code < 330).collect(), content(&now).iter().filter(|t| t.code < 330).cloned().collect());
        // Without the handles, which are of each file.
        assert_eq!(was.into_iter().filter(|t| t.code != 5).cloned().collect::<Vec<_>>(), now.into_iter().filter(|t| t.code != 5).collect::<Vec<_>>());
    };
    same(&d);
    // Moved, or edited and put back.
    let mut moved = d.clone();
    edit(&mut moved, |t| t.insert.x += 5.0);
    same(&moved);
    let mut undone = d.clone();
    edit(&mut undone, |t| t.cells[0][0].text = "other".into());
    edit(&mut undone, |t| t.cells[0][0].text = "alpha".into());
    same(&undone);
}

#[test]
fn a_table_with_other_rows_or_columns_goes_without_the_old_object() {
    let row = |t: &mut Table| {
        t.row_heights.push(0.4);
        t.cells.push(vec![cell("new"), cell("row")]);
    };
    let less = |t: &mut Table| {
        t.row_heights.remove(0);
        t.cells.remove(0);
    };
    let column = |t: &mut Table| {
        t.col_widths.push(1.0);
        t.cells.iter_mut().for_each(|r| r.push(cell("c")));
    };
    let styled = |t: &mut Table| t.row_styles = vec!["Header".into(), "Data".into()];
    // The object has a cell's style and text height in groups that are not brought up to date.
    let cell_styled = |t: &mut Table| t.cells[0][1].style = "Header".into();
    let cell_height = |t: &mut Table| t.cells[0][1].text_height = Some(0.5);
    let edits: [(&dyn Fn(&mut Table), &[&str]); 6] = [
        (&row, &["alpha", "beta", "gamma", "delta", "new", "row"]),
        (&less, &["gamma", "delta"]),
        (&column, &["alpha", "beta", "c", "gamma", "delta", "c"]),
        (&styled, &["alpha", "beta", "gamma", "delta"]),
        (&cell_styled, &["alpha", "beta", "gamma", "delta"]),
        (&cell_height, &["alpha", "beta", "gamma", "delta"]),
    ];
    for (f, expected) in edits {
        let mut d = reopened();
        edit(&mut d, f);
        let out = String::from_utf8(cadcraft_io::write(&d, "saved.dxf").unwrap()).unwrap();
        assert!(!out.contains("ACAD_XDICTIONARY"), "an extension dictionary left empty");
        let back = saved(&d);
        assert_eq!(texts(&back), expected);
        for kind in ["TABLECONTENT", "TABLEGEOMETRY", "XRECORD"] {
            assert!(object(&back, kind).is_none(), "{kind} of the old rows");
        }
        assert!(!back.foreign.dictionary.iter().any(|(k, _)| k == "ACDB_RECOMPOSE_DATA"), "a list of no table");
        // A DWG gets an object made from the table.
        let back = again(&d, "table.dwg");
        assert_eq!(texts(&back), expected);
        assert_eq!(contents(&back).concat(), expected);
    }
}

#[test]
fn sizes_and_merged_cells_follow() {
    let mut d = reopened();
    edit(&mut d, |t| {
        t.col_widths[1] = 3.5;
        t.row_heights[0] = 0.75;
        t.cells[1][0].merged = Some((1, 2));
    });
    let back = saved(&d);
    assert_eq!(before(&back, 40, "TABLECOLUMN_END"), [2.0, 3.5]);
    assert_eq!(before(&back, 40, "TABLEROW_END"), [0.75, 0.4]);
    let tags = content(&back);
    let end = tags.iter().rposition(|t| t.code == 100).unwrap();
    let range: Vec<(i32, &str)> = tags[end - 5..end].iter().map(|t| (t.code, t.value.as_str())).collect();
    assert_eq!(range, [(90, "1"), (91, "1"), (92, "0"), (93, "1"), (94, "1")]);
    assert_eq!(contents(&back), [["alpha"], ["beta"], ["gamma"], ["delta"]]);
    // Taken apart again.
    let mut back = back;
    edit(&mut back, |t| t.cells[1][0].merged = None);
    let back = saved(&back);
    let tags = content(&back);
    let end = tags.iter().rposition(|t| t.code == 100).unwrap();
    assert_eq!((tags[end - 1].code, tags[end - 1].value.as_str()), (90, "0"));
}

#[test]
fn a_cell_with_two_contents_gets_the_new_text_alone() {
    // The second content of the cell beta.
    let more = [
        (302, "CONTENT"),
        (1, "CELLCONTENT_BEGIN"),
        (90, "1"),
        (300, "VALUE"),
        (93, "0"),
        (90, "4"),
        (1, "more"),
        (94, "0"),
        (300, ""),
        (302, ""),
        (304, "ACVALUE_END"),
        (91, "0"),
        (309, "CELLCONTENT_END"),
        (1, "FORMATTEDCELLCONTENT_BEGIN"),
        (170, "0"),
        (309, "FORMATTEDCELLCONTENT_END"),
    ];
    let one = [&[(95, "1")], &more[..6], &[(1, "beta")]].concat();
    let two = [&[(95, "2")], &more[..], &more[..6], &[(1, "beta")]].concat();
    let mut d = with_groups(reopened(), &one, &two);
    assert_eq!(contents(&saved(&d)), [vec!["alpha"], vec!["more", "beta"], vec!["gamma"], vec!["delta"]]);
    // Before, a DWG was saved with the old text in the table itself.
    edit(&mut d, |t| t.cells[0][1].text = "NEW".into());
    assert_eq!(contents(&saved(&d)), [["alpha"], ["NEW"], ["gamma"], ["delta"]]);
    assert_eq!(texts(&again(&d, "table.dwg")), ["alpha", "NEW", "gamma", "delta"]);
}

/// A content's format with the text colour `color`.
fn format(color: &str) -> Vec<(i32, &str)> {
    vec![
        (170, "1"),
        (300, "CONTENTFORMAT"),
        (1, "CONTENTFORMAT_BEGIN"),
        (90, "32"),
        (91, "32"),
        (92, "4"),
        (93, "0"),
        (300, ""),
        (40, "0.0"),
        (140, "1.0"),
        (94, "5"),
        (62, color),
        (340, "0"),
        (144, "0.18"),
        (309, "CONTENTFORMAT_END"),
    ]
}

/// The drawing whose cell `text` has a content of the text colour `color`.
fn colored<'a>(d: Drawing, text: &'a str, color: &'a str) -> Drawing {
    let head =
        [(1, text), (94, "0"), (300, ""), (302, ""), (304, "ACVALUE_END"), (91, "0"), (309, "CELLCONTENT_END"), (1, "FORMATTEDCELLCONTENT_BEGIN")];
    with_groups(d, &[&head[..], &[(170, "0")]].concat(), &[&head[..], &format(color)].concat())
}

#[test]
fn the_formats_of_the_cells_stay() {
    let mut d = colored(colored(reopened(), "beta", "1"), "delta", "3");
    let colors = |d: &Drawing| content(d).iter().filter(|t| t.code == 62).map(|t| t.value.clone()).collect::<Vec<_>>();
    edit(&mut d, |t| t.cells[0][1].text = "NEW".into());
    let back = saved(&d);
    assert_eq!(contents(&back), [["alpha"], ["NEW"], ["gamma"], ["delta"]]);
    assert_eq!(colors(&back), ["1", "3"]);
    // Also while the cell has no text, in the file too.
    let mut back = back;
    edit(&mut back, |t| t.cells[0][1].text.clear());
    let mut back = saved(&back);
    assert_eq!(
        (contents(&back).concat(), texts(&back)),
        (["alpha", "", "gamma", "delta"].map(String::from).to_vec(), vec!["alpha", "", "gamma", "delta"])
    );
    assert_eq!(colors(&back), ["1", "3"]);
    assert_eq!(texts(&again(&back, "table.dwg")), ["alpha", "", "gamma", "delta"]);
    edit(&mut back, |t| t.cells[0][1].text = "again".into());
    let back = saved(&back);
    assert_eq!(contents(&back), [["alpha"], ["again"], ["gamma"], ["delta"]]);
    assert_eq!(colors(&back), ["1", "3"]);
}

#[test]
fn a_field_goes_with_the_text_it_gave() {
    // The cell beta shows a field of the table, which holds another in delta.
    let value = |text| {
        [
            (302, "CONTENT"),
            (1, "CELLCONTENT_BEGIN"),
            (90, "1"),
            (300, "VALUE"),
            (93, "0"),
            (90, "4"),
            (1, text),
            (94, "0"),
            (300, ""),
            (302, ""),
            (304, "ACVALUE_END"),
        ]
    };
    let field = |h| [(302, "CONTENT"), (1, "CELLCONTENT_BEGIN"), (90, "2"), (340, h)];
    let mut d = with_groups(reopened(), &value("beta"), &field("F0001"));
    d = with_groups(d, &value("delta"), &field("F0002"));
    d = with_groups(d, &[(92, "0"), (100, "AcDbFormattedTableData")], &[(92, "2"), (360, "F0001"), (360, "F0002"), (100, "AcDbFormattedTableData")]);
    let owner = object(&d, "TABLECONTENT").unwrap().handle.hex();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    for (h, of, child) in [("F0001", owner.as_str(), "F0003"), ("F0003", "F0001", ""), ("F0002", owner.as_str(), "")] {
        let mut tags = vec![(5, h), (330, of), (100, "AcDbField"), (1, "AcVar"), (2, h)];
        tags.extend((!child.is_empty()).then_some((360, child)));
        let tags = tags.into_iter().map(|(code, v)| RawTag { code, value: v.into() }).collect();
        f.objects.push(ForeignObject { handle: cadcraft_doc::Handle::parse_hex(h).unwrap(), kind: "FIELD".into(), tags });
    }
    let fields = |d: &Drawing| {
        let fields = d.foreign.objects.iter().filter(|o| o.kind == "FIELD");
        fields.map(|o| o.tags.iter().find(|t| t.code == 2).unwrap().value.clone()).collect::<Vec<_>>()
    };
    assert_eq!(fields(&saved(&d)), ["F0001", "F0003", "F0002"]);
    edit(&mut d, |t| t.cells[0][1].text = "NEW".into());
    let back = saved(&d);
    assert_eq!(contents(&back), [vec!["alpha"], vec!["NEW"], vec!["gamma"], vec![]]);
    assert_eq!(fields(&back), ["F0002"], "the field of the other cell");
    let tags = content(&back);
    let end = tags.iter().position(|t| t.value == "AcDbFormattedTableData").unwrap();
    assert_eq!((tags[end - 2].code, tags[end - 2].value.as_str(), tags[end - 1].code), (92, "1", 360));
    // One that another cell shows too, or that the table does not list, is not the cell's alone.
    let mut shared = with_groups(d.clone(), &field("F0002"), &field("F0001"));
    edit(&mut shared, |t| t.cells[1][0].text = "C".into());
    assert_eq!(fields(&saved(&shared)), ["F0001", "F0003", "F0002"]);
    let listed = [(92, "2"), (360, "F0001"), (360, "F0002"), (100, "AcDbFormattedTableData")];
    let unlisted = with_groups(d, &listed, &[(92, "1"), (360, "F0002"), (100, "AcDbFormattedTableData")]);
    assert_eq!(fields(&saved(&unlisted)), ["F0001", "F0003", "F0002"]);
}

#[test]
fn other_records_of_the_table_stay() {
    // The record holds something else too, after the table's part.
    let mut d = reopened();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let marked = |o: &&mut ForeignObject| o.tags.iter().any(|t| t.value == "ACAD_ROUNDTRIP_2008_TABLE_ENTITY");
    let record = f.objects.iter_mut().find(marked).unwrap();
    record.tags.extend([(102, "OTHER"), (70, "7")].map(|(code, v)| RawTag { code, value: v.into() }));
    edit(&mut d, |t| {
        t.row_heights.remove(0);
        t.cells.remove(0);
    });
    let back = saved(&d);
    assert!(object(&back, "TABLECONTENT").is_none() && object(&back, "TABLEGEOMETRY").is_none());
    let record = object(&back, "XRECORD").unwrap();
    let rest: Vec<(i32, &str)> = record.tags.iter().filter(|t| matches!(t.code, 70 | 102 | 360)).map(|t| (t.code, t.value.as_str())).collect();
    assert_eq!(rest, [(102, "OTHER"), (70, "7")]);
    assert!(back.foreign.dictionary.iter().any(|(k, _)| k == "ACDB_RECOMPOSE_DATA"), "the list still names the table");
}

#[test]
fn texts_that_read_like_marks_and_long_ones_are_texts() {
    let long = "é".repeat(600);
    let mut d = reopened();
    edit(&mut d, |t| {
        t.cells[0][0].text = "LINKEDTABLEDATACELL_BEGIN".into();
        t.cells[0][1].text = "CELLCONTENT_BEGIN".into();
        t.cells[1][0].text = long.clone();
    });
    let mut back = saved(&d);
    let expected = ["LINKEDTABLEDATACELL_BEGIN", "CELLCONTENT_BEGIN", long.as_str(), "delta"];
    assert_eq!((contents(&back).concat(), texts(&back)), (expected.map(String::from).to_vec(), expected.to_vec()));
    // In pieces of the length the table's own groups have, the last one in group 1.
    let pieces = |d: &Drawing| content(d).iter().filter(|t| t.value.starts_with('é')).map(|t| (t.code, t.value.chars().count())).collect::<Vec<_>>();
    assert_eq!(pieces(&back), [(2, 250), (2, 250), (1, 100)]);
    // And are found again by the next edit.
    edit(&mut back, |t| t.cells[1][1].text = "last".into());
    assert_eq!(contents(&saved(&back)).concat(), [expected[0], expected[1], expected[2], "last"]);
}

#[test]
fn a_table_in_a_block_is_brought_up_to_date_too() {
    let mut d = reopened();
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    let mut e = (*d.remove_entity(h).unwrap()).clone();
    if let EntityKind::Table(t) = &mut e.kind {
        t.cells[0][0].text = "NEW".into();
    }
    let mut b = cadcraft_doc::Block::new("PART");
    b.entities.push(e);
    d.blocks.insert("PART".into(), std::sync::Arc::new(b));
    let mut back = saved(&d);
    assert_eq!(contents(&back), [["NEW"], ["beta"], ["gamma"], ["delta"]]);
    // And one read in the block.
    let mut b = (**back.block("PART").unwrap()).clone();
    let mut e = (**b.entities.iter().next().unwrap()).clone();
    if let EntityKind::Table(t) = &mut e.kind {
        t.cells[0][0].text = "NEWER".into();
    }
    b.entities = Default::default();
    b.entities.push(e);
    back.blocks.insert("PART".into(), std::sync::Arc::new(b));
    assert_eq!(contents(&saved(&back)), [["NEWER"], ["beta"], ["gamma"], ["delta"]]);
}

#[test]
fn the_versions_before_2010_are_brought_up_to_date_too() {
    use cadcraft_io::{SaveOptions, Version};
    cadcraft_io::dwg_worker::allow_in_process();
    for version in [Version::R2000, Version::R2004, Version::R2007] {
        for name in ["table.dwg", "table.dxf"] {
            let opts = SaveOptions { version: Some(version), ..SaveOptions::default() };
            let through = |d: &Drawing| cadcraft_io::read(&cadcraft_io::write_with(d, name, &opts).unwrap(), name).unwrap();
            let mut d = through(&reopened());
            assert_eq!(contents(&d), [["alpha"], ["beta"], ["gamma"], ["delta"]], "{version:?} {name}");
            edit(&mut d, |t| t.cells[0][1].text = "NEW".into());
            let back = through(&d);
            assert_eq!(contents(&back), [["alpha"], ["NEW"], ["gamma"], ["delta"]], "{version:?} {name}");
        }
    }
}

#[test]
fn a_value_has_the_groups_of_the_others() {
    use cadcraft_io::{SaveOptions, Version};
    // A file before 2007 has no flags (93), unit (94), format (300) and formatted text (302).
    let mut d = reopened();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let o = f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap();
    let mut value = false;
    o.tags.retain(|t| {
        let inside = value;
        value = (value || (t.code == 300 && t.value == "VALUE")) && t.code != 304;
        !(inside && matches!(t.code, 93 | 94 | 300 | 302))
    });
    let mut d = saved(&d);
    let codes = |d: &Drawing| content(d).iter().map(|t| t.code).collect::<Vec<_>>();
    let was = codes(&d);
    edit(&mut d, |t| t.cells[0][1].text = "NEW".into());
    let back = saved(&d);
    assert_eq!(contents(&back), [["alpha"], ["NEW"], ["gamma"], ["delta"]]);
    assert_eq!(codes(&back), was);
    // The later form is kept too.
    let mut d = reopened();
    let was = codes(&d);
    edit(&mut d, |t| t.cells[0][1].text = "NEW".into());
    assert_eq!(codes(&saved(&d)), was);
    // With no value to go by, that of the file's version.
    let mut d = reopened();
    edit(&mut d, |t| t.cells.iter_mut().flatten().for_each(|c| c.text.clear()));
    for (version, flags) in [(Some(Version::R2004), 0), (Some(Version::R2007), 1), (None, 1)] {
        let opts = SaveOptions { version, ..SaveOptions::default() };
        let mut d = cadcraft_io::read(&cadcraft_io::write_with(&d, "empty.dxf", &opts).unwrap(), "empty.dxf").unwrap();
        assert_eq!(contents(&d).concat(), [""; 0]);
        // The file the table was read from counts, not the drawing it is in now.
        std::sync::Arc::make_mut(&mut d.foreign).version = None;
        edit(&mut d, |t| t.cells[0][0].text = "NEW".into());
        let back = saved(&d);
        assert_eq!(contents(&back).concat(), ["NEW"]);
        let after = |w: &&[RawTag]| w[0].value == "VALUE" && w[1].code == 93;
        assert_eq!(content(&back).windows(2).filter(after).count(), flags, "{version:?}");
    }
}

#[test]
fn a_copy_edited_on_its_own_has_a_content_object_of_its_own() {
    let mut d = reopened();
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    let mut copy = (**d.entity(h).unwrap()).clone();
    // Handles no kept object has, as the block editor takes them.
    copy.handle = cadcraft_doc::Handle(0x9000);
    let mut next = 0x9000;
    let fresh = || {
        next += 1;
        cadcraft_doc::Handle(next)
    };
    let mut copies = std::collections::BTreeMap::from([(h, copy.handle)]);
    let mut kept = (*d.foreign).clone();
    kept.keep_for_copies(&mut copies, fresh);
    d.foreign = std::sync::Arc::new(kept);
    if let EntityKind::Table(t) = &mut copy.kind {
        t.cells[0][0].text = "COPY".into();
    }
    let h = copy.handle;
    d.model.push(copy);
    let back = saved(&d);
    let objects: Vec<Vec<&str>> = back
        .foreign
        .objects
        .iter()
        .filter(|o| o.kind == "TABLECONTENT")
        .map(|o| o.tags.iter().filter(|t| t.code == 1).map(|t| t.value.as_str()).filter(|v| ["alpha", "COPY"].contains(v)).collect())
        .collect();
    assert_eq!(objects, [["alpha"], ["COPY"]]);
    // The copy names the geometry of the other table, which stays when the copy's objects go.
    d.modify_entity(h, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            t.row_heights.remove(0);
            t.cells.remove(0);
        }
    })
    .unwrap();
    let back = saved(&d);
    assert_eq!(contents(&back), [["alpha"], ["beta"], ["gamma"], ["delta"]]);
    let geometry = object(&back, "TABLEGEOMETRY").expect("the geometry of the other table").handle;
    let named = |t: &RawTag| t.code == 361 && cadcraft_doc::Handle::parse_hex(&t.value) == Some(geometry);
    assert!(object(&back, "XRECORD").unwrap().tags.iter().any(named));
}
