//! A table of another program's file that nobody edited is written back as read, with its `*T`
//! display block; an edited one is rebuilt from the model (#4178).

use cadcraft_doc::{Drawing, EntityKind, Table};

/// One DXF record as (code, value) groups.
type Groups = Vec<(i32, String)>;

fn pairs(text: &str) -> Groups {
    let lines: Vec<&str> = text.lines().collect();
    lines.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].trim().parse().unwrap(), c[1].trim().to_string())).collect()
}

fn text(groups: &[(i32, &str)]) -> String {
    groups.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

/// The `*T1` block of a table and a one-row, two-cell table that names it; `table_extra` goes
/// after the table's own groups, `cell_extra` into the first cell.
fn file(cell_extra: &[(i32, &str)], table_extra: &[(i32, &str)]) -> String {
    let mut g: Vec<(i32, &str)> = vec![
        (0, "SECTION"),
        (2, "HEADER"),
        (9, "$ACADVER"),
        (1, "AC1027"),
        (0, "ENDSEC"),
        (0, "SECTION"),
        (2, "BLOCKS"),
        (0, "BLOCK"),
        (5, "B0"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbBlockBegin"),
        (2, "*T1"),
        (70, "1"),
        (10, "0"),
        (20, "0"),
        (30, "0"),
        (3, "*T1"),
        (1, ""),
        (0, "LINE"),
        (5, "B1"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbLine"),
        (10, "0"),
        (20, "0"),
        (30, "0"),
        (11, "5"),
        (21, "0"),
        (31, "0"),
        (0, "LINE"),
        (5, "B2"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbLine"),
        (10, "0"),
        (20, "-1"),
        (30, "0"),
        (11, "5"),
        (21, "-1"),
        (31, "0"),
        (0, "MTEXT"),
        (5, "B3"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbMText"),
        (10, "0.1"),
        (20, "-0.5"),
        (30, "0"),
        (40, "0.09"),
        (41, "27"),
        (71, "4"),
        (1, "left cell"),
        (0, "MTEXT"),
        (5, "B4"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbMText"),
        (10, "2.6"),
        (20, "-0.5"),
        (30, "0"),
        (40, "0.09"),
        (41, "17"),
        (71, "4"),
        (1, "right cell"),
        (0, "ENDBLK"),
        (5, "B5"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbBlockEnd"),
        (0, "ENDSEC"),
        (0, "SECTION"),
        (2, "ENTITIES"),
        (0, "ACAD_TABLE"),
        (5, "A1"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbBlockReference"),
        (2, "*T1"),
        (10, "3"),
        (20, "4"),
        (30, "0"),
        (100, "AcDbTable"),
        (280, "0"),
        (11, "1"),
        (21, "0"),
        (31, "0"),
        (90, "22"),
        (91, "1"),
        (92, "2"),
        (93, "0"),
        (94, "0"),
        (95, "0"),
        (96, "0"),
        (141, "1"),
        (142, "2.5"),
        (142, "2.5"),
    ];
    for (i, word) in ["left cell", "right cell"].iter().enumerate() {
        g.extend([(171, "1"), (172, "0"), (173, "0"), (174, "0"), (175, "1"), (176, "1"), (91, "0"), (92, "0"), (178, "0"), (145, "0")]);
        g.extend([(170, "4"), (301, "CELL_VALUE"), (93, "4"), (90, "4"), (1, word), (94, "0"), (300, ""), (302, word), (304, "ACVALUE_END")]);
        if i == 0 {
            g.extend_from_slice(cell_extra);
        }
    }
    g.extend_from_slice(table_extra);
    g.extend([(0, "ENDSEC"), (0, "EOF")]);
    text(&g)
}

/// The groups of the first record of type `kind` in the saved file's `section`.
fn record(dxf: &str, section: &str, kind: &str, skip: usize) -> Groups {
    let all = pairs(dxf);
    let from = all.iter().position(|(c, v)| *c == 2 && v == section).unwrap();
    let body = &all[from..];
    let end = body.iter().position(|(c, v)| *c == 0 && v == "ENDSEC").unwrap();
    let body = &body[..end];
    let starts: Vec<usize> = body.iter().enumerate().filter(|(_, (c, v))| *c == 0 && v == kind).map(|(i, _)| i).collect();
    let s = starts[skip];
    let e = body[s + 1..].iter().position(|(c, _)| *c == 0).map_or(body.len(), |p| s + 1 + p);
    body[s..e].to_vec()
}

fn values(g: &Groups, code: i32) -> Vec<&str> {
    g.iter().filter(|(c, _)| *c == code).map(|(_, v)| v.as_str()).collect()
}

fn nums(g: &Groups, code: i32) -> Vec<f64> {
    values(g, code).iter().map(|v| v.parse().unwrap()).collect()
}

fn edited(d: &mut Drawing, f: impl Fn(&mut Table)) {
    let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    d.modify_entity(e, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            f(t);
        }
    })
    .unwrap();
}

/// The drawing as DXF in its own version (the file's, AC1027).
fn saved(d: &Drawing) -> String {
    String::from_utf8(cadcraft_io::write(d, "saved.dxf").unwrap()).unwrap()
}

/// The block the saved table names, as its MTEXT groups.
fn saved_block_texts(dxf: &str) -> Vec<Groups> {
    let table = record(dxf, "ENTITIES", "ACAD_TABLE", 0);
    let name = values(&table, 2)[0].to_string();
    let all = pairs(dxf);
    let from = all.iter().position(|(c, v)| *c == 2 && v == "BLOCKS").unwrap();
    let body = &all[from..];
    let body = &body[..body.iter().position(|(c, v)| *c == 0 && v == "ENDSEC").unwrap()];
    let mut records: Vec<Groups> = Vec::new();
    for g in body {
        if g.0 == 0 {
            records.push(Vec::new());
        }
        if let Some(r) = records.last_mut() {
            r.push(g.clone());
        }
    }
    let start = records.iter().position(|r| r[0].1 == "BLOCK" && values(r, 2) == [name.as_str()]).unwrap();
    records[start..].iter().take_while(|r| r[0].1 != "ENDBLK").filter(|r| r[0].1 == "MTEXT").cloned().collect()
}

#[test]
fn unedited_table_is_written_as_read() {
    let d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let dxf = saved(&d);
    let table = record(&dxf, "ENTITIES", "ACAD_TABLE", 0);
    assert_eq!(values(&table, 90).first().copied(), Some("22"), "the table's flags");
    assert_eq!(values(&table, 170), ["4", "4"], "the cells' alignment");
    let texts = saved_block_texts(&dxf);
    assert_eq!(texts.len(), 2, "the block's two texts");
    assert_eq!(nums(&texts[0], 41), [27.0], "wrap width of the left text");
    assert_eq!(nums(&texts[1], 41), [17.0], "wrap width of the right text");
    assert!(texts.iter().all(|t| nums(t, 71) == [4.0]), "attachment of the texts");
    // No CADCraft extended data: the next read sees the same foreign table again.
    assert!(!table.iter().any(|(c, _)| *c == 1001), "no CADCraft xdata on a kept table");
    // And it stays so through further saves.
    let again = saved(&cadcraft_io::read_dxf(dxf.as_bytes()).unwrap());
    let texts = saved_block_texts(&again);
    assert_eq!(nums(&texts[0], 41), [27.0]);
    assert_eq!(values(&record(&again, "ENTITIES", "ACAD_TABLE", 0), 90).first().copied(), Some("22"));
}

#[test]
fn edited_table_is_rebuilt_from_the_model() {
    let edits: [(&str, Box<dyn Fn(&mut Table)>); 6] = [
        ("another row that reads the same", Box::new(|t| t.origin_mut().rows = vec![None])),
        ("cell text", Box::new(|t| t.cells[0][0].text = "other".into())),
        ("moved", Box::new(|t| t.insert.x += 1.0)),
        ("column width", Box::new(|t| t.col_widths[0] += 1.0)),
        ("style", Box::new(|t| t.style = "Elsewhere".into())),
        ("cell height", Box::new(|t| t.cells[0][1].text_height = Some(0.2))),
    ];
    for (what, edit) in edits {
        let mut d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
        edited(&mut d, |t| edit(t));
        let dxf = saved(&d);
        let table = record(&dxf, "ENTITIES", "ACAD_TABLE", 0);
        assert_eq!(values(&table, 90).first().copied(), Some("0"), "{what}: rebuilt table has no kept flags");
        assert!(values(&table, 170).is_empty(), "{what}: rebuilt table has no kept alignment");
        let texts = saved_block_texts(&dxf);
        assert!(texts.iter().all(|t| nums(t, 41).first() != Some(&27.0)), "{what}: block rebuilt");
    }
}

#[test]
fn moved_to_another_layer_the_block_follows() {
    let mut d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    d.ensure_layer("Schedules");
    d.modify_entity(e, |e| e.common.layer = "Schedules".into()).unwrap();
    let dxf = saved(&d);
    assert_eq!(values(&record(&dxf, "ENTITIES", "ACAD_TABLE", 0), 90).first().copied(), Some("0"));
    for t in saved_block_texts(&dxf) {
        assert_eq!(values(&t, 8), ["Schedules"]);
    }
}

#[test]
fn table_naming_other_objects_is_rebuilt() {
    // A field in a cell names an object (group 340): such a table is written from the model.
    let d = cadcraft_io::read_dxf(file(&[(340, "FFFF")], &[]).as_bytes()).unwrap();
    let dxf = saved(&d);
    let table = record(&dxf, "ENTITIES", "ACAD_TABLE", 0);
    assert_eq!(values(&table, 90).first().copied(), Some("0"));
    assert!(values(&table, 170).is_empty());
}

#[test]
fn table_cadcraft_wrote_is_still_written_from_the_model() {
    // CADCraft's own tables carry their model in extended data and are rebuilt, as before.
    let d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let first = saved(&d);
    let mut d = cadcraft_io::read_dxf(first.as_bytes()).unwrap();
    edited(&mut d, |t| t.cells[0][0].text = "changed".into());
    let second = saved(&d);
    let table = record(&second, "ENTITIES", "ACAD_TABLE", 0);
    assert!(table.iter().any(|(c, v)| *c == 1000 && v == "TABLE"), "a rebuilt table carries CADCraft's data");
}

#[test]
fn cells_in_another_form_than_the_file_writes_are_rebuilt() {
    // The file's cells hold 2007-style value blocks; an R2000 file writes them the older way.
    let d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let dxf = cadcraft_io::write_dxf(&d);
    let table = record(&dxf, "ENTITIES", "ACAD_TABLE", 0);
    assert_eq!(values(&table, 90).first().copied(), Some("0"));
    assert!(values(&table, 301).is_empty());
}

#[test]
fn block_naming_a_layer_the_drawing_lost_is_rebuilt() {
    let mut d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    d.layers.retain(|l| l.name != "0");
    let dxf = saved(&d);
    assert_eq!(values(&record(&dxf, "ENTITIES", "ACAD_TABLE", 0), 90).first().copied(), Some("0"));
}

#[test]
fn copies_of_a_kept_table_do_not_share_block_handles() {
    let mut d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let t = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().clone();
    d.add(&cadcraft_doc::Space::Model, t.common.clone(), t.kind.clone()).unwrap();
    let dxf = saved(&d);
    let mut handles: Vec<String> = pairs(&dxf).into_iter().filter(|(c, _)| *c == 5).map(|(_, v)| v).collect();
    let n = handles.len();
    handles.sort();
    handles.dedup();
    assert_eq!(handles.len(), n, "every handle of the file is used once");
}

#[test]
fn block_text_in_a_style_the_drawing_lost_is_rebuilt() {
    let mut d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    d.text_styles.by_name_mut("Standard").expect("the block's text style exists").name = "Renamed".into();
    let dxf = saved(&d);
    assert_eq!(values(&record(&dxf, "ENTITIES", "ACAD_TABLE", 0), 90).first().copied(), Some("0"));
}

fn flags_after(d: &Drawing) -> Option<String> {
    values(&record(&saved(d), "ENTITIES", "ACAD_TABLE", 0), 90).first().map(|s| s.to_string())
}

fn transformed(m: cadcraft_geom::Mat3) -> Drawing {
    let mut d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    d.modify_entity(e, |e| e.kind.transform(&m)).unwrap();
    d
}

#[test]
fn moved_scaled_rotated_or_mirrored_away_from_its_corner_is_rebuilt() {
    use cadcraft_geom::{Mat3, Vec2};
    let corner = Vec2::new(3.0, 4.0);
    let far = Vec2::new(-10.0, 7.0);
    let cases = [
        ("move", Mat3::translate(Vec2::new(1.0, 0.0))),
        ("scale about the corner", Mat3::scale_about(corner, 2.0)),
        ("scale about another point", Mat3::scale_about(far, 0.5)),
        ("rotate about another point", Mat3::rotate_about(far, 0.5)),
        ("mirror across a line away from the corner", Mat3::mirror(Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0))),
    ];
    for (what, m) in cases {
        assert_eq!(flags_after(&transformed(m)).as_deref(), Some("0"), "{what}");
    }
}

#[test]
fn an_undo_snapshot_keeps_what_the_edit_dropped() {
    let before = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let mut after = before.clone();
    edited(&mut after, |t| t.cells[0][0].text = "other".into());
    assert_eq!(flags_after(&after).as_deref(), Some("0"));
    assert_eq!(flags_after(&before).as_deref(), Some("22"), "the snapshot taken before the edit");
}

#[test]
fn kept_data_does_not_make_tables_differ() {
    let d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let EntityKind::Table(t) = &d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().kind else { unreachable!() };
    assert!(t.kept.is_some());
    let bare = Table { kept: None, ..t.clone() };
    assert_eq!(&bare, t);
    assert!(!serde_json::to_string(t).unwrap().contains("kept"));
}

fn flags_of(text: &str) -> Option<String> {
    flags_after(&cadcraft_io::read_dxf(text.as_bytes()).unwrap())
}

#[test]
fn kept_only_when_the_block_can_be_written_back_whole() {
    let base = file(&[], &[]);
    assert_eq!(flags_of(&base).as_deref(), Some("22"), "the plain file is kept");
    // A base point other than the origin is not written back.
    let shifted = base.replace("10\n0\n20\n0\n30\n0\n3\n*T1\n", "10\n1\n20\n0\n30\n0\n3\n*T1\n");
    assert_ne!(shifted, base);
    assert_eq!(flags_of(&shifted).as_deref(), Some("0"), "block base point");
    // Foreign data on an entity of the block is not carried.
    let tagged = base.replace("71\n4\n1\nleft cell\n0\nMTEXT", "71\n4\n1\nleft cell\n1001\nVENDOR\n1000\nlabel\n0\nMTEXT");
    assert_ne!(tagged, base);
    assert_eq!(flags_of(&tagged).as_deref(), Some("0"), "xdata on a block entity");
    // A handle group 320..329 names an object the block's new handles would not match.
    assert_eq!(flags_of(&file(&[(320, "FFFF")], &[])).as_deref(), Some("0"), "group 320");
}

#[test]
fn a_second_table_naming_the_block_counts_even_when_it_is_not_kept() {
    // The second table holds a pointer group, so it is never kept, but it still names the block.
    let second = [
        (0, "ACAD_TABLE"),
        (5, "A2"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbBlockReference"),
        (2, "*T1"),
        (10, "9"),
        (20, "9"),
        (30, "0"),
        (100, "AcDbTable"),
        (340, "FFFF"),
        (90, "22"),
        (91, "0"),
        (92, "0"),
    ];
    let d = cadcraft_io::read_dxf(file(&[], &second).as_bytes()).unwrap();
    assert_eq!(flags_after(&d).as_deref(), Some("0"));
}

#[test]
fn each_reason_a_block_is_not_retained_is_guarded() {
    let base = file(&[], &[]);
    // An extension dictionary on a block entity.
    let xdic = base.replace("71\n4\n1\nleft cell\n0\nMTEXT", "71\n4\n1\nleft cell\n102\n{ACAD_XDICTIONARY\n360\nFFFF\n102\n}\n0\nMTEXT");
    assert_ne!(xdic, base);
    assert_eq!(flags_of(&xdic).as_deref(), Some("0"), "extension dictionary on a block entity");
    // An image in the block: the block writer does not plan or write it here.
    let image = "0\nIMAGE\n5\nB9\n100\nAcDbEntity\n8\n0\n100\nAcDbRasterImage\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n12\n0\n22\n1\n32\n0\n13\n100\n23\n100\n";
    let with_image = base.replace("0\nENDBLK\n", &format!("{image}0\nENDBLK\n"));
    assert_ne!(with_image, base);
    assert_eq!(flags_of(&with_image).as_deref(), Some("0"), "image in the block");
    // A table the reader cut down (more rows declared than cells given).
    let trimmed = base.replace("91\n1\n92\n2\n", "91\n20000\n92\n2\n");
    assert_ne!(trimmed, base);
    assert_eq!(flags_of(&trimmed).as_deref(), Some("0"), "table cut down by the reader");
    // Extended data on the BLOCK record itself: the writer's block header carries none.
    let header = base.replace("3\n*T1\n1\n\n0\nLINE", "3\n*T1\n1\n\n1001\nOTHERAPP\n1000\nnote\n0\nLINE");
    assert_ne!(header, base);
    assert_eq!(flags_of(&header).as_deref(), Some("0"), "xdata on the BLOCK record");
    let header_xdic = base.replace("3\n*T1\n1\n\n0\nLINE", "3\n*T1\n1\n\n102\n{ACAD_XDICTIONARY\n360\nFFFF\n102\n}\n0\nLINE");
    assert_ne!(header_xdic, base);
    assert_eq!(flags_of(&header_xdic).as_deref(), Some("0"), "extension dictionary on the BLOCK record");
    // Extended data and an extension dictionary on the ENDBLK record: the writer's footer has neither.
    let footer = base.replace("100\nAcDbBlockEnd\n", "100\nAcDbBlockEnd\n1001\nOTHERAPP\n1000\nnote\n");
    assert_ne!(footer, base);
    assert_eq!(flags_of(&footer).as_deref(), Some("0"), "xdata on the ENDBLK record");
    let footer_xdic = base.replace("100\nAcDbBlockEnd\n", "100\nAcDbBlockEnd\n102\n{ACAD_XDICTIONARY\n360\nFFFF\n102\n}\n");
    assert_ne!(footer_xdic, base);
    assert_eq!(flags_of(&footer_xdic).as_deref(), Some("0"), "extension dictionary on the ENDBLK record");
    // An entity kind the block writer cannot emit (an unknown record type).
    let unknown = base.replace("0\nENDBLK\n", "0\nXYZWIDGET\n5\nB9\n100\nAcDbEntity\n8\n0\n0\nENDBLK\n");
    assert_ne!(unknown, base);
    assert_eq!(flags_of(&unknown).as_deref(), Some("0"), "unknown entity in the block");
    // A nested table in the block (naming another block, so it does not claim this one).
    let nested = base.replace(
        "0\nENDBLK\n",
        "0\nACAD_TABLE\n5\nB10\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n2\n*T9\n10\n9\n20\n9\n30\n0\n100\nAcDbTable\n90\n22\n91\n0\n92\n0\n0\nENDBLK\n",
    );
    assert_ne!(nested, base);
    assert_eq!(flags_of(&nested).as_deref(), Some("0"), "nested table in the block");
}

#[test]
fn a_block_the_reader_partly_skipped_is_rebuilt() {
    // A stray VERTEX (no polyline before it) is a record the reader skips: the block it came from
    // is not a whole saved display block, so the table is rebuilt rather than written back short.
    let stray = file(&[], &[]).replace("0\nENDBLK\n", "0\nVERTEX\n5\nB12\n10\n0\n20\n0\n30\n0\n0\nENDBLK\n");
    let d = cadcraft_io::read_dxf(stray.as_bytes()).unwrap();
    let dxf = saved(&d);
    let table = record(&dxf, "ENTITIES", "ACAD_TABLE", 0);
    assert_eq!(values(&table, 90).first().copied(), Some("0"), "rebuilt table has no kept flags");
    assert!(values(&table, 170).is_empty(), "rebuilt table has no kept alignment");
}

fn with_text(extra: &str, style: &str) -> String {
    let text = format!(
        "0\nTEXT\n5\nB8\n100\nAcDbEntity\n8\n0\n100\nAcDbText\n10\n0.1\n20\n-0.2\n30\n0\n40\n0.09\n1\nabc\n7\n{style}\n{extra}100\nAcDbText\n"
    );
    file(&[], &[]).replace("0\nENDBLK\n", &format!("{text}0\nENDBLK\n"))
}

#[test]
fn retained_text_needs_its_style_and_no_fitting() {
    // Control: plain left-aligned TEXT in an existing style is kept.
    assert_eq!(flags_of(&with_text("", "Standard")).as_deref(), Some("22"));
    // A style the drawing does not have would be named in group 7 of the saved block.
    assert_eq!(flags_of(&with_text("", "NoSuchStyle")).as_deref(), Some("0"), "text style is gone");
    // Aligned (72 = 3) and fit (72 = 5) text take their size from the font it was read with.
    let aligned = with_text("72\n3\n11\n2\n21\n-0.2\n31\n0\n", "Standard");
    assert_eq!(flags_of(&aligned).as_deref(), Some("0"), "aligned text");
    let fit = with_text("72\n5\n11\n2\n21\n-0.2\n31\n0\n", "Standard");
    assert_eq!(flags_of(&fit).as_deref(), Some("0"), "fit text");
}

#[test]
fn a_cadcraft_table_naming_the_same_block_stops_the_foreign_one_being_kept() {
    let ours = [
        (0, "ACAD_TABLE"),
        (5, "A2"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbBlockReference"),
        (2, "*T1"),
        (10, "9"),
        (20, "9"),
        (30, "0"),
        (100, "AcDbTable"),
        (90, "0"),
        (91, "0"),
        (92, "0"),
        (1001, "CADCRAFT"),
        (1000, "TABLE"),
        (1070, "0"),
        (1070, "0"),
        (1040, "0.18"),
        (1000, "Standard"),
    ];
    let d = cadcraft_io::read_dxf(file(&[], &ours).as_bytes()).unwrap();
    assert_eq!(flags_after(&d).as_deref(), Some("0"));
}

#[test]
fn table_style_changed_since_reading_rebuilds_the_table() {
    let mut d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    match d.table_styles.iter_mut().find(|s| s.name == "Standard") {
        Some(s) => s.text_height += 1.0,
        None => d.table_styles.push(cadcraft_doc::TableStyle { name: "Standard".into(), ..cadcraft_doc::TableStyle::default() }),
    }
    let dxf = saved(&d);
    assert_eq!(values(&record(&dxf, "ENTITIES", "ACAD_TABLE", 0), 90).first().copied(), Some("0"));
}

#[test]
fn two_tables_naming_one_block_are_rebuilt() {
    let second = [
        (0, "ACAD_TABLE"),
        (5, "A2"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbBlockReference"),
        (2, "*T1"),
        (10, "9"),
        (20, "9"),
        (30, "0"),
        (100, "AcDbTable"),
        (90, "22"),
        (91, "0"),
        (92, "0"),
    ];
    let d = cadcraft_io::read_dxf(file(&[], &second).as_bytes()).unwrap();
    let dxf = saved(&d);
    assert_eq!(values(&record(&dxf, "ENTITIES", "ACAD_TABLE", 0), 90).first().copied(), Some("0"));
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn unedited_table_keeps_its_block_through_a_dwg_save() {
    // The DWG writer models the table entity itself (its flags and cell alignment are not among
    // what it holds), but the display block is the file's own.
    cadcraft_io::dwg_worker::allow_in_process();
    let d = cadcraft_io::read_dxf(file(&[], &[]).as_bytes()).unwrap();
    let bytes = cadcraft_io::write(&d, "table.dwg").unwrap();
    let back = saved(&cadcraft_io::read(&bytes, "table.dwg").unwrap());
    let texts = saved_block_texts(&back);
    assert_eq!(texts.len(), 2);
    assert_eq!(nums(&texts[0], 41), [27.0]);
    assert_eq!(nums(&texts[1], 41), [17.0]);
    assert!(texts.iter().all(|t| nums(t, 71) == [4.0]));
}

/// Only the table's content object says that its row is a title row, and the extension dictionary
/// stays without it as it has another entry.
#[test]
fn a_title_row_stays_one_without_the_content_object() {
    let objects = [
        (0, "ENDSEC"),
        (0, "SECTION"),
        (2, "OBJECTS"),
        (0, "DICTIONARY"),
        (5, "C1"),
        (330, "A1"),
        (100, "AcDbDictionary"),
        (3, "ACAD_XREC_ROUNDTRIP"),
        (360, "C2"),
        (3, "OTHER"),
        (360, "C4"),
        (0, "XRECORD"),
        (5, "C2"),
        (330, "C1"),
        (100, "AcDbXrecord"),
        (102, "ACAD_ROUNDTRIP_2008_TABLE_ENTITY"),
        (360, "C3"),
        (0, "TABLECONTENT"),
        (5, "C3"),
        (330, "C2"),
        (1, "TABLEROW_BEGIN"),
        (90, "1"),
        (309, "TABLEROW_END"),
        (0, "XRECORD"),
        (5, "C4"),
        (330, "C1"),
        (100, "AcDbXrecord"),
        (1, "other"),
    ];
    let dxf = file(&[], &objects);
    let own = text(&[(0, "ACAD_TABLE"), (5, "A1")]);
    let with_dictionary = text(&[(0, "ACAD_TABLE"), (5, "A1"), (102, "{ACAD_XDICTIONARY"), (360, "C1"), (102, "}")]);
    assert!(dxf.contains(&own));
    let mut d = cadcraft_io::read_dxf(dxf.replace(&own, &with_dictionary).as_bytes()).unwrap();
    let title = |d: &Drawing| d.model.iter().find_map(|e| if let EntityKind::Table(t) = &e.kind { Some((t.title, t.header)) } else { None }).unwrap();
    let was = title(&d);
    assert!(was.0, "the content object says so");
    edited(&mut d, |t| t.origin_mut().rows = vec![None]);
    let back = cadcraft_io::read_dxf(saved(&d).as_bytes()).unwrap();
    assert!(back.foreign.objects.iter().all(|o| o.kind != "TABLECONTENT"), "an object without the cells");
    assert!(back.foreign.objects.iter().any(|o| o.tags.iter().any(|t| t.value == "other")), "the other entry");
    assert_eq!(title(&back), was);
}
