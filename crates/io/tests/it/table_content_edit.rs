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
    let edits: [(&dyn Fn(&mut Table), &[&str]); 3] = [
        (&row, &["alpha", "beta", "gamma", "delta", "new", "row"]),
        (&less, &["gamma", "delta"]),
        (&column, &["alpha", "beta", "c", "gamma", "delta", "c"]),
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
    // A text height is that of both.
    let mut high = d.clone();
    edit(&mut high, |t| t.cells[0][1].text_height = Some(0.5));
    let high = saved(&high);
    assert_eq!((heights(&high), contents(&high).swap_remove(1)), (vec![0.5; 3], vec!["more".to_string(), "beta".into()]));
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

/// The groups of a content that is the text `text`, up to its last flags.
fn value(text: &str) -> [(i32, &str); 11] {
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
}

/// Those of a content that is the field of handle `h`.
fn field(h: &str) -> [(i32, &str); 4] {
    [(302, "CONTENT"), (1, "CELLCONTENT_BEGIN"), (90, "2"), (340, h)]
}

#[test]
fn a_field_goes_with_the_text_it_gave() {
    // The cell beta shows a field of the table, which holds another in delta.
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
    let mut new_row = d.clone();
    replaced(&mut new_row, [Some(0), None], [Some(0), Some(1)], |_| ());
    assert_eq!(codes(&saved(&new_row)), was);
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

/// `d` with a copy of its first table, as the block editor makes copies, and the copy's handle:
/// `free`, from which on no kept object has one.
fn with_copy(mut d: Drawing, free: u64) -> (Drawing, cadcraft_doc::Handle) {
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    let mut copy = (**d.entity(h).unwrap()).clone();
    copy.handle = cadcraft_doc::Handle(free);
    let mut next = free;
    let fresh = || {
        next += 1;
        cadcraft_doc::Handle(next)
    };
    let mut copies = std::collections::BTreeMap::from([(h, copy.handle)]);
    let mut kept = (*d.foreign).clone();
    kept.keep_for_copies(&mut copies, fresh);
    d.foreign = std::sync::Arc::new(kept);
    let h = copy.handle;
    d.model.push(copy);
    (d, h)
}

#[test]
fn a_copy_edited_on_its_own_has_a_content_object_of_its_own() {
    let (mut d, h) = with_copy(reopened(), 0x9000);
    d.modify_entity(h, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            t.cells[0][0].text = "COPY".into();
        }
    })
    .unwrap();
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

/// The table of handle `h` without its first row.
fn without_a_row(d: &mut Drawing, h: cadcraft_doc::Handle) {
    d.modify_entity(h, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            t.row_heights.remove(0);
            t.cells.remove(0);
        }
    })
    .unwrap();
}

#[test]
fn a_copy_keeps_the_geometry_when_the_first_tables_objects_go() {
    let d = reopened();
    let first = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    let (d, second) = with_copy(d, 0x9000);
    let (d, third) = with_copy(d, 0xA000);
    let remove = |d: &mut Drawing, h| {
        d.remove_entity(h).unwrap();
    };
    let edits: [(&str, &dyn Fn(&mut Drawing), usize); 5] = [
        ("a row less", &|d| without_a_row(d, first), 2),
        ("removed", &|d| remove(d, first), 2),
        ("a row less and a copy removed", &|d| (remove(d, second), without_a_row(d, first)).1, 1),
        ("both removed", &|d| (remove(d, second), remove(d, first)).1, 1),
        ("only the copies removed", &|d| (remove(d, second), remove(d, third)).1, 1),
    ];
    for (what, f, left) in edits {
        let mut d = d.clone();
        f(&mut d);
        let back = saved(&d);
        let geometry = object(&back, "TABLEGEOMETRY").unwrap_or_else(|| panic!("{what}: no geometry"));
        let named = |t: &RawTag| t.code == 361 && cadcraft_doc::Handle::parse_hex(&t.value) == Some(geometry.handle);
        let records = || back.foreign.objects.iter().filter(|o| o.kind == "XRECORD" && o.tags.iter().any(|t| t.code == 361));
        assert_eq!(records().count(), left, "{what}");
        assert!(records().all(|o| o.tags.iter().any(named)), "{what}: an empty reference");
        let owner = cadcraft_doc::foreign::owner_of(&geometry.tags);
        assert!(records().any(|o| Some(o.handle) == owner), "{what}: the owner");
    }
    // Nothing is left when all go.
    let mut d = d;
    for h in [first, second, third] {
        without_a_row(&mut d, h);
    }
    let back = saved(&d);
    for kind in ["TABLECONTENT", "TABLEGEOMETRY", "XRECORD"] {
        assert!(object(&back, kind).is_none(), "{kind}");
    }
}

/// The table with a red beta, a field in gamma and the block DOOR in the last cell, which shows no
/// text, as another program's file has them.
fn rich() -> Drawing {
    let mut d = reopened();
    edit(&mut d, |t| t.cells[1][1].text.clear());
    let mut d = colored(saved(&d), "beta", "1");
    d.blocks.insert("DOOR".into(), std::sync::Arc::new(cadcraft_doc::Block::new("DOOR")));
    d = with_groups(d, &value("gamma"), &field("F0001"));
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
    d = with_groups(d, &[(95, "0")], &block);
    d = with_groups(d, &[(92, "0"), (100, "AcDbFormattedTableData")], &[(92, "1"), (360, "F0001"), (100, "AcDbFormattedTableData")]);
    let owner = object(&d, "TABLECONTENT").unwrap().handle.hex();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let tags = [(5, "F0001"), (330, owner.as_str()), (100, "AcDbField"), (1, "AcVar"), (2, "F0001")];
    let tags = tags.into_iter().map(|(code, v)| RawTag { code, value: v.into() }).collect();
    f.objects.push(ForeignObject { handle: cadcraft_doc::Handle(0xF0001), kind: "FIELD".into(), tags });
    f.targets.insert(cadcraft_doc::Handle(0xF0002), ("BLOCK_RECORD".into(), "DOOR".into()));
    let d = saved(&d);
    assert_rich(&d, "as read");
    d
}

fn assert_rich(d: &Drawing, what: &str) {
    let tags = content(d);
    assert!(tags.iter().any(|t| t.code == 62 && t.value == "1"), "{what}: the colour");
    let kinds: Vec<&str> = tags.windows(2).filter(|w| w[0].value == "CELLCONTENT_BEGIN" && w[1].code == 90).map(|w| w[1].value.as_str()).collect();
    assert_eq!(kinds, ["1", "1", "2", "4"], "{what}: the field and the block");
    let named = |kind: &str| {
        let at = tags.windows(3).find(|w| w[0].value == "CELLCONTENT_BEGIN" && w[1].value == kind && w[2].code == 340);
        cadcraft_doc::Handle::parse_hex(&at.unwrap()[2].value).unwrap()
    };
    assert_eq!(object(d, "FIELD").map(|o| o.handle), Some(named("2")), "{what}: the field object");
    assert_eq!(d.foreign.targets.get(&named("4")).map(|k| k.1.as_str()), Some("DOOR"), "{what}: the block");
}

/// The table turned, mirrored or scaled by `m`.
fn transform(d: &mut Drawing, m: cadcraft_doc::geom::Mat3) {
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    d.modify_entity(h, |e| e.kind.transform(&m)).unwrap();
}

/// The groups of the content object that are no handles.
fn plain(d: &Drawing) -> Vec<RawTag> {
    content(d).iter().filter(|t| !cadcraft_doc::foreign::is_handle_group(t.code) && t.code != 5).cloned().collect()
}

#[test]
fn a_turned_or_mirrored_table_keeps_its_content_object_as_read() {
    use cadcraft_doc::geom::{Mat3, Vec2};
    let was = rich();
    for degrees in [10.0_f64, 45.0, 120.0] {
        for mirror in [false, true] {
            let mut d = was.clone();
            let turn = Mat3::rotate_about(Vec2::new(1.0, 2.0), degrees.to_radians());
            transform(&mut d, if mirror { Mat3::scale(-1.0, 1.0).then(turn) } else { turn });
            let back = saved(&d);
            assert_rich(&back, &format!("{degrees} {mirror}"));
            assert_eq!(plain(&back), plain(&was), "{degrees} {mirror}");
        }
    }
    // By 10 degrees the factor is not exactly 1: without room for that, each length is another one.
    assert_ne!(Mat3::rotate_about(Vec2::new(1.0, 2.0), 10.0_f64.to_radians()).scale_factor(), 1.0);
}

#[test]
fn a_table_of_the_same_rows_and_columns_keeps_what_its_cells_have() {
    let scaled = |d: &mut Drawing| transform(d, cadcraft_doc::geom::Mat3::scale(2.0, 2.0));
    let styled = |d: &mut Drawing| {
        d.table_styles.push(cadcraft_doc::TableStyle { name: "Mine".into(), ..Default::default() });
        edit(d, |t| t.style = "Mine".into());
    };
    let title = |d: &mut Drawing| edit(d, |t| t.title = true);
    let rows = |d: &mut Drawing| edit(d, |t| t.row_styles = vec!["Header".into(), "Data".into()]);
    let cell_styled = |d: &mut Drawing| edit(d, |t| t.cells[1][1].style = "Header".into());
    let height = |d: &mut Drawing| edit(d, |t| t.cells.iter_mut().flatten().for_each(|c| c.text_height = Some(0.5)));
    let edits: [(&str, &dyn Fn(&mut Drawing)); 6] = [
        ("scale", &scaled),
        ("table style", &styled),
        ("title", &title),
        ("row styles", &rows),
        ("cell style", &cell_styled),
        ("cell heights", &height),
    ];
    let was = rich();
    for (what, f) in edits {
        let mut d = was.clone();
        f(&mut d);
        let back = saved(&d);
        assert_rich(&back, what);
        assert_eq!(texts(&back), ["alpha", "beta", "gamma", ""], "{what}");
        assert_eq!(table(&back), table(&d), "{what}");
        // A DWG save takes the field and the block from the object.
        let kinds = |d: &Drawing| {
            let starts = |w: &&[RawTag]| w[0].value == "CELLCONTENT_BEGIN" && w[1].code == 90;
            content(d).windows(2).filter(starts).map(|w| w[1].value.clone()).collect::<Vec<_>>()
        };
        assert_eq!(kinds(&again(&d, "table.dwg")), ["1", "1", "2", "4"], "{what}");
    }
}

/// The number after each mark `mark` of the content object.
fn numbers<'a>(d: &'a Drawing, mark: &str) -> Vec<&'a str> {
    content(d).windows(2).filter(|w| w[0].code == 1 && w[0].value == mark && w[1].code == 90).map(|w| w[1].value.as_str()).collect()
}

#[test]
fn styles_follow() {
    let mut d = reopened();
    assert_eq!((numbers(&d, "TABLEROW_BEGIN"), numbers(&d, "TABLECELL_BEGIN")), (vec!["1", "2"], vec!["0"; 4]));
    let style = |d: &Drawing| {
        let last = content(d).last().unwrap();
        assert_eq!(last.code, 340);
        d.foreign.targets.get(&cadcraft_doc::Handle::parse_hex(&last.value).unwrap()).unwrap().1.clone()
    };
    assert_eq!(style(&d), "STANDARD");
    d.table_styles.push(cadcraft_doc::TableStyle { name: "Mine é".into(), ..Default::default() });
    edit(&mut d, |t| {
        t.style = "Mine é".into();
        t.title = true;
        t.row_styles = vec!["Header".into()];
        t.cells[1][0].style = "Data".into();
        t.cells[1][1].style = "Custom".into();
    });
    let back = saved(&d);
    assert_eq!(style(&back), "MINE é");
    assert_eq!((numbers(&back, "TABLEROW_BEGIN"), numbers(&back, "TABLECELL_BEGIN")), (vec!["2", "2"], vec!["0", "0", "3", "0"]));
    // A row in a style of the user has the number of its place. The others are as before.
    let mut d = back;
    edit(&mut d, |t| {
        t.style = "Standard".into();
        t.row_styles = vec!["Custom".into()];
        t.cells[1][0].style.clear();
    });
    let mut back = saved(&d);
    assert_eq!(style(&back), "STANDARD");
    assert_eq!((numbers(&back, "TABLEROW_BEGIN"), numbers(&back, "TABLECELL_BEGIN")), (vec!["1", "2"], vec!["0"; 4]));
    // Its place changes without the row's style.
    edit(&mut back, |t| t.title = false);
    let mut back = saved(&back);
    assert_eq!(numbers(&back, "TABLEROW_BEGIN"), ["3", "2"]);
    // Numbers of the file's own cell styles stay, but for a row or a cell in another style now.
    let f = std::sync::Arc::make_mut(&mut back.foreign);
    let tags = &mut f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap().tags;
    let marks = |t: &RawTag| t.code == 1 && matches!(t.value.as_str(), "TABLEROW_BEGIN" | "TABLECELL_BEGIN");
    let at: Vec<usize> = (0..tags.len()).filter(|i| marks(&tags[*i])).collect();
    for i in at {
        tags[i + 1].value = "101".into();
    }
    edit(&mut back, |t| {
        t.title = true;
        t.cells[0][0].text = "NEW".into();
        t.cells[0][1].style = "Data".into();
        t.row_styles = vec!["Custom".into(), "Header".into()];
    });
    let back = saved(&back);
    assert_eq!((numbers(&back, "TABLEROW_BEGIN"), numbers(&back, "TABLECELL_BEGIN")), (vec!["101", "2"], vec!["101", "3", "101", "101"]));
}

/// The text heights (144) of the content object whose format has one of its own, with its flags.
fn heights(d: &Drawing) -> Vec<f64> {
    let tags = content(d);
    let starts = (0..tags.len()).filter(|i| tags[*i].code == 1 && tags[*i].value == "CONTENTFORMAT_BEGIN");
    let of = |i: usize| {
        let own = tags[i + 1].value.parse::<i64>().unwrap() & 0x80 != 0;
        own.then(|| tags[i..].iter().find(|t| t.code == 144).unwrap().value.parse().unwrap())
    };
    starts.filter_map(of).collect()
}

/// How many formats of the content object (TABLEFORMAT) say that they have a text height of their own.
fn height_overrides(d: &Drawing) -> usize {
    let flags = |w: &&[RawTag]| w[0].value == "TABLEFORMAT_BEGIN" && w[2].value == "1" && w[3].code == 91;
    content(d).windows(4).filter(flags).filter(|w| w[3].value.parse::<i64>().unwrap() & 0x80 != 0).count()
}

#[test]
fn a_cells_own_text_height_follows() {
    // In a cell with a colour of its own and in one without anything.
    let mut d = rich();
    assert_eq!(heights(&d), [0.0; 0]);
    let set = |d: &mut Drawing, h: Option<f64>| {
        edit(d, |t| {
            t.cells[0][0].text_height = h;
            t.cells[0][1].text_height = h;
        });
    };
    let own = |d: &Drawing| table(d).cells.iter().flatten().map(|c| c.text_height).collect::<Vec<_>>();
    set(&mut d, Some(0.5));
    let mut d = saved(&d);
    // Of the content and of the cell, as the table's own groups have it.
    assert_eq!(heights(&d), [0.5; 4]);
    assert_eq!(height_overrides(&d), 2);
    assert_eq!(own(&d), [Some(0.5), Some(0.5), None, None]);
    assert_eq!(own(&again(&d, "table.dwg")), own(&d));
    // With another text too, and with none of its own again.
    edit(&mut d, |t| t.cells[0][0].text = "NEW".into());
    set(&mut d, Some(0.75));
    let mut d = saved(&d);
    assert_eq!((heights(&d), contents(&d).swap_remove(0)), (vec![0.75; 4], vec!["NEW".to_string()]));
    let mut high = d.clone();
    set(&mut d, None);
    let back = saved(&d);
    assert_eq!((heights(&back), height_overrides(&back)), (Vec::new(), 0));
    assert_eq!(own(&again(&back, "table.dwg")), [None; 4]);
    assert_rich(&back, "no height");
    // Another program can say it in the property words, after those of the overrides.
    let f = std::sync::Arc::make_mut(&mut high.foreign);
    let tags = &mut f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap().tags;
    let words =
        |w: &[RawTag]| (w[0].code == 90 && w[1].code == 91 || w[0].code == 91 && w[1].code == 92) && w[0].value.parse::<i64>().unwrap() & 0x80 != 0;
    let at: Vec<usize> = (1..tags.len()).filter(|i| words(&tags[i - 1..=*i])).collect();
    assert_eq!(at.len(), 6);
    for i in at {
        tags[i].value = "128".into();
    }
    set(&mut high, None);
    assert_eq!(own(&again(&high, "table.dwg")), [None; 4]);
}

#[test]
fn a_scaled_table_is_scaled_once() {
    let mut d = reopened();
    edit(&mut d, |t| t.cells[0][0].text_height = Some(0.5));
    transform(&mut d, cadcraft_doc::geom::Mat3::scale(2.0, 2.0));
    for name in ["saved.dxf", "table.dwg"] {
        let back = again(&again(&d, name), name);
        assert_eq!(table(&back), table(&d), "{name}");
        assert_eq!(before(&back, 40, "TABLECOLUMN_END"), [4.0, 4.0], "{name}");
        // A DWG has it once.
        let heights = heights(&back);
        assert!(!heights.is_empty() && heights.iter().all(|h| *h == 0.5), "{name}: {heights:?}");
    }
}

/// The kind of each content in the object: 1 a value, 2 a field, 4 a block.
fn kinds(d: &Drawing) -> Vec<&str> {
    numbers(d, "CELLCONTENT_BEGIN")
}

#[test]
fn a_block_next_to_a_text_stays_when_the_text_changes() {
    // The block DOOR before the red text beta, in one cell.
    let block = [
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
    for color in [None, Some("1")] {
        let mut d = reopened();
        if let Some(color) = color {
            d = colored(d, "beta", color);
        }
        let beta = value("beta");
        let mut d = with_groups(d, &[&[(95, "1")], &beta[..]].concat(), &[&[(95, "2")], &block[..], &beta[..]].concat());
        d.blocks.insert("DOOR".into(), std::sync::Arc::new(cadcraft_doc::Block::new("DOOR")));
        std::sync::Arc::make_mut(&mut d.foreign).targets.insert(cadcraft_doc::Handle(0xF0002), ("BLOCK_RECORD".into(), "DOOR".into()));
        let d = saved(&d);
        assert_eq!((kinds(&d), texts(&d)), (vec!["1", "4", "1", "1", "1"], vec!["alpha", "beta", "gamma", "delta"]));
        let with = |text: &str| {
            let mut d = d.clone();
            edit(&mut d, |t| t.cells[0][1].text = text.into());
            d
        };
        let red = |d: &Drawing| content(d).iter().filter(|t| t.code == 62 && t.value == "1").count();
        let new = with("NEW");
        for back in [saved(&new), again(&new, "table.dwg")] {
            assert_eq!(kinds(&back), ["1", "4", "1", "1", "1"], "{color:?}");
            assert_eq!(contents(&back), [["alpha"], ["NEW"], ["gamma"], ["delta"]], "{color:?}");
            assert_eq!(red(&back), red(&d), "{color:?}");
        }
        // Without text the block is alone, or next to the format for the next text.
        let empty = saved(&with(""));
        let left: &[&str] = if color.is_some() { &["1", "4", "1", "1", "1"] } else { &["1", "4", "1", "1"] };
        assert_eq!((kinds(&empty), red(&empty)), (left.to_vec(), red(&d)), "{color:?}");
        assert_eq!(texts(&empty), ["alpha", "", "gamma", "delta"], "{color:?}");
        let counts: Vec<usize> = content(&empty).iter().filter(|t| t.code == 95).map(|t| t.value.parse().unwrap()).collect();
        assert_eq!(counts, [1, left.len() - 3, 1, 1], "{color:?}");
        // Nothing shows that the block is there, so a new text doesn't take its place.
        let mut again = empty;
        edit(&mut again, |t| t.cells[0][1].text = "more".into());
        let back = saved(&again);
        assert_eq!((kinds(&back), red(&back)), (vec!["1", "4", "1", "1", "1"], red(&d)), "{color:?}");
        assert_eq!(contents(&back), [["alpha"], ["more"], ["gamma"], ["delta"]], "{color:?}");
    }
}

/// The mark of a row comes after its cells.
#[test]
fn a_row_with_a_text_like_its_mark_gets_its_style() {
    for column in [0, 1] {
        let mut d = reopened();
        edit(&mut d, |t| t.cells.iter_mut().for_each(|row| row[column].text = "TABLEROW_BEGIN".into()));
        let mut d = saved(&d);
        assert_eq!(numbers(&d, "TABLEROW_BEGIN"), ["1", "2"]);
        edit(&mut d, |t| t.row_styles = vec!["Header".into(), "Title".into()]);
        assert_eq!(numbers(&saved(&d), "TABLEROW_BEGIN"), ["2", "1"], "column {column}");
    }
}

/// Rows or columns replaced: where each one was, as the table commands note it.
fn replaced(d: &mut Drawing, rows: [Option<usize>; 2], columns: [Option<usize>; 2], f: impl FnOnce(&mut Table)) {
    edit(d, |t| {
        t.origin_mut().rows = rows.to_vec();
        t.origin_mut().columns = columns.to_vec();
        f(t);
    });
}

#[test]
fn the_cells_of_a_replaced_row_or_column_are_new_ones() {
    let red = |d: &Drawing| content(d).iter().any(|t| t.code == 62 && t.value == "1");
    let same = [Some(0), Some(1)];
    // Rich has a red beta in the first row, and a field and a block in the second.
    let cases = [
        ("the last row", [Some(0), None], same, true, vec!["1", "1", "1"], 0),
        ("the first row", [None, Some(1)], same, false, vec!["1", "1", "2", "4"], 1),
        ("the last column", same, [Some(0), None], false, vec!["1", "1", "2"], 1),
        ("the first column", same, [None, Some(1)], true, vec!["1", "1", "1", "4"], 0),
        ("the last row moved up", [Some(1), None], same, false, vec!["1", "1", "1"], 0),
    ];
    let was = rich();
    for (what, rows, columns, is_red, expected, fields) in cases {
        let mut d = was.clone();
        replaced(&mut d, rows, columns, |_| ());
        let back = saved(&d);
        assert_eq!(texts(&back), texts(&d), "{what}");
        assert_eq!(red(&back), is_red, "{what}: the colour");
        assert_eq!(kinds(&back), expected, "{what}");
        assert_eq!(back.foreign.objects.iter().filter(|o| o.kind == "FIELD").count(), fields, "{what}: the field object");
        assert!(object(&back, "TABLEGEOMETRY").is_some(), "{what}");
        assert_eq!(
            table(&back),
            table(&{
                let mut d = d.clone();
                edit(&mut d, |t| t.origin = None);
                d
            }),
            "{what}"
        );
        let back = again(&d, "table.dwg");
        assert_eq!((red(&back), kinds(&back)), (is_red, expected), "{what}: DWG");
    }
}

/// One with nothing but new cells has the groups of an object made for it.
#[test]
fn a_new_cell_is_written_as_in_a_new_object() {
    let change = |t: &mut Table| {
        t.cells = vec![vec![cell("a"), cell("b")], vec![cell("c"), cell("d")]];
        (t.row_heights, t.col_widths) = (vec![0.5, 0.75], vec![1.5, 3.0]);
        (t.title, t.header) = (true, true);
    };
    // Its first row and column have a colour of their own too.
    let row = [(309, "TABLEFORMAT_END"), (309, "FORMATTEDTABLEDATAROW_END"), (1, "TABLEROW_BEGIN"), (90, "1")];
    let column = [(100, "AcDbLinkedTableData"), (90, "2"), (300, "COLUMN"), (1, "LINKEDTABLEDATACOLUMN_BEGIN"), (300, "")];
    let was = with_groups(rich(), &row, &[&[(62, "3")], &row[..]].concat());
    let was = with_groups(was, &column, &[&column[..4], &[(300, "a name")]].concat());
    let mut d = was.clone();
    replaced(&mut d, [None, None], [None, None], change);
    let mut fresh = Drawing::new_imperial();
    let mut t = table(&reopened()).clone();
    t.kept = None;
    change(&mut t);
    fresh.add(&Space::Model, Common::default(), EntityKind::Table(t)).unwrap();
    assert_eq!(plain(&saved(&d)), plain(&again(&fresh, "table.dwg")));
    // One with a style and a text height of its own has them as a cell that was there.
    let own = |t: &mut Table| {
        t.cells[1][0].style = "Header".into();
        (t.title, t.header) = (true, true);
        t.cells[1][0].text = "new".into();
        t.cells[1][0].text_height = Some(0.5);
        // The cells of the first row, which stays, change too.
        t.cells[0][0].merged = Some((1, 2));
        t.cells[0][0].text = "edited".into();
        t.cells[0][0].text_height = Some(0.25);
    };
    let (mut new, mut old) = (reopened(), reopened());
    replaced(&mut new, [Some(0), None], [Some(0), Some(1)], own);
    edit(&mut old, own);
    assert_eq!(plain(&saved(&new)), plain(&saved(&old)));
}

/// Unedited tables that name the geometry object of another record leave it there. One of a table
/// that is gone: `a_copy_keeps_the_geometry_when_the_first_tables_objects_go`.
#[test]
fn a_geometry_object_stays_with_the_record_it_belongs_to() {
    let handle = |d: &Drawing, kind: &str| object(d, kind).unwrap().handle;
    let with = |d: &mut Drawing, h: cadcraft_doc::Handle, f: &dyn Fn(&mut ForeignObject)| {
        f(std::sync::Arc::make_mut(&mut d.foreign).objects.iter_mut().find(|o| o.handle == h).unwrap());
    };
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    // The record of an application.
    let mut d = reopened();
    let geometry = handle(&d, "TABLEGEOMETRY");
    let other = cadcraft_doc::Handle(0xF0003);
    let list = d.foreign.dictionary.iter().find(|(k, _)| k == "ACDB_RECOMPOSE_DATA").unwrap().1;
    let root = d.foreign.objects.iter().find(|o| o.handle == list).and_then(|o| cadcraft_doc::foreign::owner_of(&o.tags)).unwrap();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let tags = vec![tag(5, "F0003"), tag(330, &root.hex()), tag(100, "AcDbXrecord"), tag(1, "other"), tag(360, &geometry.hex())];
    f.objects.push(ForeignObject { handle: other, kind: "XRECORD".into(), tags });
    f.dictionary.push(("OTHER".into(), other));
    with(&mut d, geometry, &|o| o.tags.iter_mut().filter(|t| t.code == 330).for_each(|t| t.value = "F0003".into()));
    let owner = |d: &Drawing| {
        let h = cadcraft_doc::foreign::owner_of(&object(d, "TABLEGEOMETRY").unwrap().tags).unwrap();
        d.foreign.objects.iter().find(|o| o.handle == h).unwrap().clone()
    };
    assert!(owner(&saved(&d)).tags.iter().any(|t| t.value == "other"));
    // An object of another kind, in the record of a table that is gone.
    let (mut d, _) = with_copy(reopened(), 0x9000);
    let geometry = handle(&d, "TABLEGEOMETRY");
    with(&mut d, geometry, &|o| o.kind = "MATERIAL".into());
    let first = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    d.remove_entity(first).unwrap();
    assert!(object(&saved(&d), "MATERIAL").is_none());
    // The record of a table that has no content object to edit.
    let d = reopened();
    let first = handle(&d, "TABLECONTENT");
    let (mut d, _) = with_copy(d, 0x9000);
    with(&mut d, first, &|o| o.kind = "TABLEOTHER".into());
    let back = saved(&d);
    let kind = owner(&back).tags.iter().find(|t| t.code == 360).and_then(|t| cadcraft_doc::Handle::parse_hex(&t.value)).unwrap();
    assert_eq!(back.foreign.objects.iter().find(|o| o.handle == kind).unwrap().kind, "TABLEOTHER");
}

/// Which cell is in which row can't be told: the object goes, it does not get a cell elsewhere.
#[test]
fn an_object_with_other_cells_in_its_rows_is_left_out() {
    let mut d = reopened();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let o = f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap();
    let at = |mark: &str| o.tags.iter().enumerate().filter(|(_, t)| t.value == mark).map(|(i, _)| i).collect::<Vec<_>>();
    let (begins, ends) = (at("CELL"), at("TABLECELL_END"));
    // The first cell of the second row goes to the end of the first row.
    let moved: Vec<RawTag> = o.tags.drain(begins[2]..=ends[2]).collect();
    o.tags.splice(ends[1] + 1..ends[1] + 1, moved);
    assert_eq!(contents(&saved(&d)), [["alpha"], ["beta"], ["gamma"], ["delta"]]);
    for rows in [[Some(0), Some(1)], [Some(0), None]] {
        let mut d = d.clone();
        replaced(&mut d, rows, [Some(0), Some(1)], |t| t.cells[1][0].text = "NEW".into());
        let back = saved(&d);
        assert!(object(&back, "TABLECONTENT").is_none());
        assert_eq!(texts(&back), ["alpha", "beta", "NEW", "delta"]);
    }
}

/// Without a mark of the cell or row that changed, the next mark is that of another one: the object
/// goes and the other cells are not changed.
#[test]
fn an_object_without_a_mark_of_what_changed_is_left_out() {
    // Whether the object is in the file: a broken one is not read either.
    let written = |d: &Drawing| String::from_utf8(cadcraft_io::write(d, "saved.dxf").unwrap()).unwrap().contains("LINKEDTABLEDATACELL_BEGIN");
    // The object with a red first cell, without its group `mark` number `nth`.
    let without = |code: i32, mark: &str, nth: usize| {
        let mut d = colored(reopened(), "alpha", "1");
        let f = std::sync::Arc::make_mut(&mut d.foreign);
        let o = f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap();
        let at = o.tags.iter().enumerate().filter(|(_, t)| t.code == code && t.value == mark).nth(nth).unwrap().0;
        o.tags.remove(at);
        d
    };
    let height: fn(&mut Table) = |t| t.cells[0][0].text_height = Some(0.5);
    let style: fn(&mut Table) = |t| t.cells[0][0].style = "_TITLE".into();
    let styles: fn(&mut Table) = |t| t.row_styles = vec![String::new(), "Header".into()];
    let first_row: fn(&mut Table) = |t| t.origin_mut().rows = vec![None, Some(1)];
    let second_row: fn(&mut Table) = |t| t.origin_mut().rows = vec![Some(0), None];
    let second_column: fn(&mut Table) = |t| t.origin_mut().columns = vec![Some(0), None];
    let cases = [
        ("the end of the first cell, and its height", 309, "TABLECELL_END", 0, height),
        ("the style of the first cell", 1, "TABLECELL_BEGIN", 0, style),
        ("the style of the second row", 1, "TABLEROW_BEGIN", 1, styles),
        ("the end of the first cell, in a new row", 309, "TABLECELL_END", 0, first_row),
        ("the end of the last cell, in a new row", 309, "TABLECELL_END", 3, second_row),
        ("the start of the second column, a new one", 1, "LINKEDTABLEDATACOLUMN_BEGIN", 1, second_column),
    ];
    for (what, code, mark, nth, change) in cases {
        let d = without(code, mark, nth);
        assert!(object(&saved(&d), "TABLECONTENT").is_some(), "{what}: nothing changed");
        let mut d = d;
        edit(&mut d, change);
        let back = saved(&d);
        assert_eq!(texts(&back), ["alpha", "beta", "gamma", "delta"], "{what}");
        assert!(!written(&d), "{what}");
    }
    // The end of the first cell among the marks of the second.
    let mut d = without(309, "TABLECELL_END", 0);
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let tags = &mut f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap().tags;
    let second = tags.iter().enumerate().filter(|(_, t)| t.value == "LINKEDTABLEDATACELL_BEGIN").nth(1).unwrap().0;
    tags.insert(second + 1, RawTag { code: 309, value: "TABLECELL_END".into() });
    assert!(written(&d));
    edit(&mut d, |t| t.origin_mut().columns = vec![None, Some(1)]);
    assert!(!written(&d));
}

/// Which cells lose what, by where they were when the table was read.
#[test]
fn the_cells_that_lose_a_field_or_block_are_known() {
    let lost = |d: &Drawing| cadcraft_io::table_cells_lost(d).into_iter().map(|((_, r, c), n)| ((r, c), n)).collect::<Vec<_>>();
    let mut d = rich();
    assert!(lost(&d).is_empty());
    edit(&mut d, |t| {
        t.origin_mut().rows.insert(0, None);
        t.row_heights.insert(0, 0.4);
        t.cells.insert(0, vec![cell(""), cell("")]);
    });
    assert_eq!(lost(&d), [((1, 0), (1, 0)), ((1, 1), (0, 1))]);
    edit(&mut d, |t| t.cells[2][0].text = "NEW".into());
    assert_eq!(lost(&d), [((1, 1), (0, 1))]);
}

/// A cell without all its marks still has its place, and what it had is lost with the object.
#[test]
fn what_a_cell_without_a_mark_has_is_lost_too() {
    let lost = |d: &Drawing| cadcraft_io::table_cells_lost(d).into_iter().map(|((_, r, c), n)| ((r, c), n)).collect::<Vec<_>>();
    for (code, mark) in [(1, "LINKEDTABLEDATACELL_BEGIN"), (309, "LINKEDTABLEDATACELL_END")] {
        for nth in 0..4 {
            let mut d = rich();
            let f = std::sync::Arc::make_mut(&mut d.foreign);
            let tags = &mut f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap().tags;
            let at = tags.iter().enumerate().filter(|(_, t)| t.code == code && t.value == mark).nth(nth).unwrap().0;
            tags.remove(at);
            assert!(lost(&d).is_empty(), "{mark} {nth}: nothing changed");
            edit(&mut d, |t| {
                t.cells[1][0].text = "NEW".into();
                t.origin_mut().rows.push(None);
                t.row_heights.push(0.4);
                t.cells.push(vec![cell(""), cell("")]);
            });
            assert_eq!(lost(&d), [((1, 1), (0, 1))], "{mark} {nth}");
        }
    }
}

/// The format of a value can read like the start of a cell.
#[test]
fn a_cell_with_the_value_format_cell_keeps_what_the_others_have() {
    let mut d = rich();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let tags = &mut f.objects.iter_mut().find(|o| o.kind == "TABLECONTENT").unwrap().tags;
    // The first format is that of the first column; the cells' come after the first contents.
    let first = tags.iter().position(|t| t.code == 309 && t.value == "LINKEDTABLEDATACELL_END").unwrap();
    let format = first + tags[first..].iter().position(|t| t.code == 309 && t.value == "TABLEFORMAT_END").unwrap();
    tags.insert(format, RawTag { code: 300, value: "CELL".into() });
    edit(&mut d, |t| t.cells[0][0].text_height = Some(0.5));
    assert!(cadcraft_io::table_cells_lost(&d).is_empty());
    assert_rich(&saved(&d), "another height");
}

/// The table can list a field that is another object's.
#[test]
fn a_field_of_another_object_stays_when_a_cell_with_it_changes() {
    let mut d = rich();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let other = f.objects.iter().find(|o| o.kind == "ACAD_TABLESTYLE" || o.kind == "TABLESTYLE").or(f.objects.first()).unwrap().handle.hex();
    let field = f.objects.iter_mut().find(|o| o.kind == "FIELD").unwrap();
    field.tags.iter_mut().find(|t| t.code == 330).unwrap().value = other;
    edit(&mut d, |t| t.cells[1][0].text = "NEW".into());
    let back = saved(&d);
    assert_eq!(contents(&back)[2], ["NEW"]);
    assert!(object(&back, "FIELD").is_some());
}

/// What a save says it leaves out is what the file has no more (#5239).
#[test]
fn the_fields_and_blocks_a_save_leaves_out_are_counted() {
    fn add_row(t: &mut Table, at: usize) {
        t.origin_mut().rows.insert(at, None);
        t.row_heights.insert(at, 0.4);
        t.cells.insert(at, vec![cell(""), cell("")]);
    }
    fn delete_row(t: &mut Table, at: usize) {
        t.origin_mut().rows.remove(at);
        t.row_heights.remove(at);
        t.cells.remove(at);
    }
    fn delete_column(t: &mut Table, at: usize) {
        t.origin_mut().columns.remove(at);
        t.col_widths.remove(at);
        t.cells.iter_mut().for_each(|row| _ = row.remove(at));
    }
    // The second row of rich has a field in its first cell and a block in the other one. With what
    // the user took out of the table.
    type Case = (&'static str, fn(&mut Table), [usize; 2]);
    let cases: [Case; 10] = [
        ("nothing", |_| (), [0, 0]),
        ("another text", |t| t.cells[0][0].text = "NEW".into(), [0, 0]),
        ("a row at the end", |t| add_row(t, 2), [0, 0]),
        ("a row at the top", |t| add_row(t, 0), [0, 0]),
        ("without the first row", |t| delete_row(t, 0), [0, 0]),
        ("without the second row", |t| delete_row(t, 1), [1, 1]),
        ("without the first column", |t| delete_column(t, 0), [1, 0]),
        (
            "the first row replaced",
            |t| {
                delete_row(t, 0);
                add_row(t, 0);
            },
            [0, 0],
        ),
        (
            "the second row moved up",
            |t| {
                delete_row(t, 0);
                add_row(t, 1);
            },
            [0, 0],
        ),
        (
            "a row, and a text in place of the field",
            |t| {
                t.cells[1][0].text = "NEW".into();
                add_row(t, 2);
            },
            [1, 0],
        ),
    ];
    let merged = {
        let mut d = rich();
        edit(&mut d, |t| t.cells[1][0].merged = Some((1, 2)));
        saved(&d)
    };
    let count = |d: &Drawing| match object(d, "TABLECONTENT") {
        Some(_) => ["2", "4"].map(|kind| kinds(d).iter().filter(|k| **k == kind).count()),
        None => [0, 0],
    };
    let was = rich();
    assert_eq!((count(&was), count(&merged)), ([1, 1], [1, 1]));
    // As the command does it: the text of merged cells moves on with their first column.
    let first_column: fn(&mut Table) = |t| {
        t.cells[1][1].text = t.cells[1][0].text.clone();
        delete_column(t, 0);
    };
    let cases = cases.map(|(what, change, out)| (&was, what, change, out)).into_iter();
    let cases = cases.chain([(&merged, "merged cells without their first column", first_column, [0, 0])]);
    let mut warned = 0;
    for (was, what, change, taken_out) in cases {
        let mut d = was.clone();
        edit(&mut d, change);
        type Lost = fn(&Drawing, cadcraft_io::Version) -> std::collections::BTreeMap<String, usize>;
        for (name, lost) in [("saved.dxf", cadcraft_io::dxf_compat_lost as Lost), ("saved.dwg", cadcraft_io::dwg_compat_lost)] {
            let lost = lost(&d, cadcraft_io::save_version(&d));
            let said = ["table field", "table block"].map(|kind| lost.get(kind).copied().unwrap_or(0));
            let left = count(&again(&d, name));
            assert_eq!([0, 1].map(|i| said[i] + taken_out[i] + left[i]), [1, 1], "{what}, {name}: {lost:?}");
            warned += usize::from(!lost.is_empty());
        }
    }
    assert!(warned > 0);
}

/// A file can say that every cell reaches over all the others, in a table with most rows taken out.
#[test]
fn merged_cells_of_any_size_are_looked_at_once() {
    let mut d = reopened();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    for kept in f.tables.values_mut() {
        let t = &mut std::sync::Arc::make_mut(kept).table;
        let wide = TableCell { merged: Some((u32::MAX, u32::MAX)), ..cell("") };
        t.cells = vec![vec![wide; 100]; 10_000];
        (t.row_heights, t.col_widths) = (vec![0.4; 10_000], vec![2.0; 100]);
    }
    edit(&mut d, |t| (t.origin_mut().rows, t.origin_mut().columns) = (vec![Some(0), Some(9_999)], vec![Some(0), Some(99)]));
    assert!(cadcraft_io::dxf_compat_lost(&d, cadcraft_io::save_version(&d)).is_empty());
}
