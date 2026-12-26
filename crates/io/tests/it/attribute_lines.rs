//! Multiline attributes in a DXF before 2018 (#4173): an ordinary attribute for each line, and an
//! `ACAD_MLATT` record in the first line's extension dictionary with the attribute's own tag and
//! text. They are read as one attribute and written as lines again.
//!
//! The files are synthetic, laid out as the DXF Reference describes the record: block TAG with a
//! two-line definition LABEL, and a reference whose LABEL has its own two lines and which has the
//! ordinary attribute ROOM too.

use cadcraft_doc::{Attrib, Drawing, EntityKind};
use cadcraft_io::{SaveOptions, Version, read_dxf};

/// DXF text from lines of `code value`.
fn dxf(src: &str) -> String {
    let groups = src.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| l.split_once(' ').unwrap_or((l, "")));
    groups.map(|(code, value)| format!("{code}\n{value}\n")).collect()
}

/// One line's record of type `kind`, whose extension dictionary is `dictionary`.
fn line(kind: &str, handle: &str, owner: &str, dictionary: &str, tag: &str, text: &str, y: f64) -> String {
    let xdict = if dictionary.is_empty() { String::new() } else { format!("102 {{ACAD_XDICTIONARY\n360 {dictionary}\n102 }}") };
    let (class, prompt) = if kind == "ATTDEF" { ("AcDbAttributeDefinition", "3 Site") } else { ("AcDbAttribute", "") };
    format!(
        "0 {kind}\n5 {handle}\n{xdict}\n330 {owner}\n100 AcDbEntity\n8 0\n100 AcDbText\n10 2\n20 {y}\n30 0\n40 2\n1 {text}\n7 Standard\n\
         100 {class}\n280 0\n{prompt}\n2 {tag}\n70 0\n280 1\n"
    )
}

/// The extension dictionary `dictionary` of the first line `head`, and its records.
fn records(dictionary: &str, head: &str, kind: i32, other: &str, y: f64, text: &str) -> String {
    format!(
        "0 DICTIONARY\n5 {dictionary}\n330 {head}\n100 AcDbDictionary\n280 1\n281 1\n3 ACAD_MLATT\n360 {dictionary}1\n3 ACAD_XREC_ROUNDTRIP\n360 {dictionary}2\n\
         0 XRECORD\n5 {dictionary}1\n330 {dictionary}\n100 AcDbXrecord\n280 1\n70 {kind}\n70 0\n70 1\n340 {other}\n10 2\n20 {y}\n30 0\n40 1\n2 LABEL\n\
         1 Embedded Object\n10 2\n20 {y}\n30 0\n40 2\n41 0\n46 0\n71 7\n72 5\n1 {text}\n7 Standard\n73 1\n44 1\n\
         0 XRECORD\n5 {dictionary}2\n330 {dictionary}\n100 AcDbXrecord\n280 1\n102 ACAD_MATT_HEIGHT\n140 2\n"
    )
}

/// A 2013 file with the lines.
fn lines_file() -> String {
    let definition = [line("ATTDEF", "31", "1D", "60", "LABEL_001", "SITE", 6.0), line("ATTDEF", "32", "1D", "", "LABEL_002", "NAME", 2.6)].concat();
    let attributes = [
        line("ATTRIB", "41", "40", "70", "LABEL_001", "NORTH", 56.0),
        line("ATTRIB", "42", "40", "", "LABEL_002", "WELL 7", 52.6),
        line("ATTRIB", "43", "40", "", "ROOM", "B2", 45.0),
    ]
    .concat();
    let objects = [records("60", "31", 4, "32", 6.0, "SITE\\PNAME"), records("70", "41", 2, "42", 56.0, "{\\C1;NORTH}\\PWELL 7")].concat();
    dxf(&format!(
        "0 SECTION\n2 HEADER\n9 $ACADVER\n1 AC1027\n9 $HANDSEED\n5 1000\n0 ENDSEC\n\
         0 SECTION\n2 TABLES\n0 TABLE\n2 BLOCK_RECORD\n5 1\n330 0\n100 AcDbSymbolTable\n70 2\n\
         0 BLOCK_RECORD\n5 1F\n330 1\n100 AcDbSymbolTableRecord\n100 AcDbBlockTableRecord\n2 *Model_Space\n340 0\n\
         0 BLOCK_RECORD\n5 1D\n330 1\n100 AcDbSymbolTableRecord\n100 AcDbBlockTableRecord\n2 TAG\n340 0\n0 ENDTAB\n0 ENDSEC\n\
         0 SECTION\n2 BLOCKS\n0 BLOCK\n5 24\n330 1D\n100 AcDbEntity\n8 0\n100 AcDbBlockBegin\n2 TAG\n70 2\n10 0\n20 0\n30 0\n3 TAG\n1\n\
         {definition}0 ENDBLK\n5 25\n330 1D\n100 AcDbEntity\n8 0\n100 AcDbBlockEnd\n0 ENDSEC\n\
         0 SECTION\n2 ENTITIES\n0 INSERT\n5 40\n330 1F\n100 AcDbEntity\n8 0\n100 AcDbBlockReference\n66 1\n2 TAG\n10 0\n20 50\n30 0\n\
         {attributes}0 SEQEND\n5 44\n330 40\n100 AcDbEntity\n8 0\n0 ENDSEC\n\
         0 SECTION\n2 OBJECTS\n0 DICTIONARY\n5 C\n330 0\n100 AcDbDictionary\n281 1\n{objects}0 ENDSEC\n0 EOF\n"
    ))
}

fn read(text: &str) -> Drawing {
    read_dxf(text.as_bytes()).unwrap()
}

fn attributes(d: &Drawing) -> &[Attrib] {
    d.model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(&i.attribs[..]) } else { None }).expect("the reference")
}

fn definitions(d: &Drawing) -> Vec<&Attrib> {
    d.block("TAG").expect("the block").entities.iter().filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a) } else { None }).collect()
}

/// Each attribute's tag and text.
fn texts(d: &Drawing) -> Vec<(&str, &str)> {
    attributes(d).iter().map(|a| (a.tag.as_str(), a.text.value.as_str())).collect()
}

fn edit(d: &mut Drawing, change: impl Fn(&mut Attrib)) {
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).expect("the reference").handle;
    d.model.modify(h, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            change(&mut i.attribs[0]);
        }
    });
}

fn saved(d: &Drawing, version: Version) -> String {
    String::from_utf8(cadcraft_io::write_with(d, "x.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap()).unwrap()
}

/// The records of type `kind` in a file, each as its groups.
fn records_of(text: &str, kind: &str) -> Vec<Vec<(String, String)>> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<Vec<(String, String)>> = Vec::new();
    for [code, value] in lines.as_chunks().0 {
        let group = (code.trim().to_string(), value.to_string());
        if group.0 == "0" {
            out.push(Vec::new());
        }
        out.last_mut().expect("a file starts with a record").push(group);
    }
    out.retain(|r| r[0].1 == kind);
    out
}

fn values<'a>(record: &'a [(String, String)], code: &str) -> Vec<&'a str> {
    record.iter().filter(|(c, _)| c == code).map(|(_, v)| v.as_str()).collect()
}

#[test]
fn the_lines_are_read_as_one_attribute() {
    let d = read(&lines_file());
    assert_eq!(texts(&d), [("LABEL", "NORTH\nWELL 7"), ("ROOM", "B2")]);
    let label = &attributes(&d)[0];
    let m = label.multiline.as_ref().expect("multiline");
    assert_eq!(m.mtext.contents, "{\\C1;NORTH}\\PWELL 7", "with the record's formatting");
    assert_eq!((m.mtext.insert.y, m.mtext.attach), (56.0, 7));
    // Every line is locked in place; the record says whether the attribute is.
    assert!(!label.modes.lock_position && attributes(&d)[1].modes.lock_position);

    let defs = definitions(&d);
    assert_eq!(
        defs.iter().map(|a| (a.tag.as_str(), a.prompt.as_str(), a.text.value.as_str())).collect::<Vec<_>>(),
        [("LABEL", "Site", "SITE\nNAME")]
    );

    // Nothing of the lines is left beside the attribute.
    let now = saved(&d, Version::R2018);
    assert!(!now.contains("ACAD_MLATT") && !now.contains("ACAD_MATT_HEIGHT") && !now.contains("LABEL_00"));
    assert_eq!(attributes(&read(&now))[0].multiline, label.multiline);
}

/// Read as separate lines, the first line's edit was lost: the DWG was written from the record,
/// and a DXF had both texts.
#[test]
fn an_edit_is_saved_in_a_file_of_any_version() {
    let mut d = read(&lines_file());
    edit(&mut d, |a| a.text.value = "SOUTH\nWELL 8\nDRY".into());
    let expected = [("LABEL", "SOUTH\nWELL 8\nDRY"), ("ROOM", "B2")];
    for version in [Version::R2007, Version::R2010, Version::R2013, Version::R2018] {
        assert_eq!(texts(&read(&saved(&d, version))), expected, "{version:?}");
    }
    cadcraft_io::dwg_worker::allow_in_process();
    let dwg = cadcraft_io::write_with(&d, "x.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
    assert_eq!(texts(&cadcraft_io::read(&dwg, "x.dwg").unwrap()), expected);
}

/// A program that takes the lines for ordinary attributes leaves the record as it was.
#[test]
fn a_line_edited_without_its_record_is_kept() {
    let d = read(&lines_file().replace("\nWELL 7\n7\n", "\nWELL {9}\n7\n"));
    assert_eq!(texts(&d), [("LABEL", "NORTH\nWELL {9}"), ("ROOM", "B2")]);
    let d = read(&lines_file().replace("\nWELL 7\n7\n", "\nWELL #7\n7\n"));
    assert_eq!(texts(&d)[0], ("LABEL", "NORTH\nWELL #7"));
    // Only its blanks edited.
    let d = read(&lines_file().replace("\nWELL 7\n7\n", "\nWELL  7\n7\n"));
    assert_eq!(texts(&d)[0], ("LABEL", "NORTH\nWELL  7"));
    // Without all lines the record has the text; with an edited one too, one attribute has not both.
    for edited in ["SOUTH", "NORT", ""] {
        let file = lines_file().replace("\nNORTH\n7\n", &format!("\n{edited}\n7\n"));
        let missing = file.replace("340\n42\n", "340\n4F\n");
        assert_eq!(texts(&read(&missing)), [("LABEL_001", edited), ("LABEL_002", "WELL 7"), ("ROOM", "B2")]);
        // Named twice, the other line is there.
        let twice = file.replace("340\n42\n", "340\n42\n340\n42\n");
        assert_eq!(texts(&read(&twice)), [("LABEL", format!("{edited}\nWELL 7").as_str()), ("ROOM", "B2")]);
    }
    let missing = lines_file().replace("\nNORTH\n7\n", "\nNORTH  WEST\n7\n").replace("C1;NORTH}", "C1;NORTH WEST}").replace("340\n42\n", "340\n4F\n");
    assert_eq!(texts(&read(&missing))[0], ("LABEL_001", "NORTH  WEST"));
    // Both lines cleared: neither the lines nor the record's text is lost.
    let cleared = lines_file().replace("\nNORTH\n7\n", "\n\n7\n").replace("\nWELL 7\n7\n", "\n\n7\n");
    let d = read(&cleared);
    assert_eq!(texts(&d), [("LABEL_001", ""), ("LABEL_002", ""), ("ROOM", "B2")]);
    assert!(saved(&d, Version::R2013).lines().any(|l| l == "{\\C1;NORTH}\\PWELL 7"));
    // The same text wrapped at other places is no edit: the formatting stays.
    let d = read(&lines_file().replace("\nNORTH\n7\n", "\nNORTH WELL\n7\n").replace("\nWELL 7\n7\n", "\n7\n7\n"));
    assert_eq!(attributes(&d)[0].multiline.as_ref().unwrap().mtext.contents, "{\\C1;NORTH}\\PWELL 7");
}

/// Such a program moves the lines with their block reference, and not the text in the record.
#[test]
fn lines_moved_without_their_record_are_kept_where_they_are() {
    let moved = |turn: &str| {
        let place = |x: &str, y: &str| format!("{x}\n20\n{y}\n30\n0\n40\n2\n");
        let mut file = lines_file();
        for (y, x2, y2) in [("56", "902", "856"), ("52.6", "905.4", "856")] {
            let at = place(x2, y2) + &format!("50\n{turn}\n");
            assert!(file.contains(&place("2", y)));
            file = file.replacen(&(place("2", y) + "1\n"), &(at + "1\n"), 1);
        }
        attributes(&read(&file))[0].multiline.clone().expect("multiline").mtext
    };
    for (turn, angle) in [("0", 0.0), ("90", std::f64::consts::FRAC_PI_2)] {
        let m = moved(turn);
        assert_eq!(m.contents, "{\\C1;NORTH}\\PWELL 7");
        assert!((m.rotation - angle).abs() < 1e-9, "{turn}: {}", m.rotation);
        let off = (m.insert.x - 902.0).hypot(m.insert.y - 856.0);
        assert!(off < 10.0, "{turn}: the text is at its first line, not {off} from it");
    }
    // Up only, the text is where it was above the ground.
    let raise = |file: String, text: &str| file.replace(&format!("30\n0\n40\n2\n1\n{text}\n"), &format!("30\n9\n40\n2\n1\n{text}\n"));
    let raised = raise(lines_file(), "NORTH");
    // One line alone moved: one attribute cannot be in both places.
    assert_eq!(texts(&read(&raised))[1].0, "LABEL_002");
    let m = attributes(&read(&raise(raised, "WELL 7")))[0].multiline.clone().expect("multiline").mtext;
    assert_eq!((m.insert.x, m.insert.y, m.insert.z), (2.0, 56.0, 9.0));
    // The same with a third line that is missing.
    let missing = |file: &str| file.replace("70\n1\n340\n42\n", "70\n2\n340\n42\n340\n4F\n").replace("\\PWELL 7\n", "\\PWELL 7\\PEAST\n");
    let one = raise(missing(&lines_file()), "WELL 7");
    assert_eq!(texts(&read(&one)), [("LABEL_001", "NORTH"), ("LABEL_002", "WELL 7"), ("ROOM", "B2")]);
    let m = attributes(&read(&raise(one, "NORTH")))[0].multiline.clone().expect("multiline").mtext;
    assert_eq!((m.contents.as_str(), m.insert.z), ("{\\C1;NORTH}\\PWELL 7\\PEAST", 9.0));
    // Seen from below, a line's point and rotation are in a plane of their own.
    let below = |file: String, y: &str, x: &str| {
        let normal = "210\n0\n220\n0\n230\n-1\n";
        file.replacen(&format!("10\n2\n20\n{y}\n30\n0\n40\n2\n1\n"), &format!("10\n{x}\n20\n{y}\n30\n0\n40\n2\n{normal}1\n"), 1)
    };
    let file = lines_file().replace("\nEmbedded Object\n10\n2\n20\n56\n", "\nEmbedded Object\n11\n-1\n21\n0\n31\n0\n10\n2\n20\n56\n");
    let first = below(file, "56", "-2");
    assert_eq!(texts(&read(&below(first.clone(), "52.6", "-2"))), [("LABEL", "NORTH\nWELL 7"), ("ROOM", "B2")]);
    assert_eq!(texts(&read(&below(first, "52.6", "-900")))[1], ("LABEL_002", "WELL 7"));
    // A text drawn away from its attribute's own point is not a moved one when it is read again.
    let mut d = read(&lines_file());
    edit(&mut d, |a| {
        a.text.insert.x += 900.0;
        a.multiline.as_mut().unwrap().mtext.rotation = 1.0;
    });
    let again = read(&saved(&d, Version::R2013));
    let [m, was] = [&again, &d].map(|d| &attributes(d)[0].multiline.as_ref().expect("multiline").mtext);
    assert_eq!((m.insert, &m.contents), (was.insert, &was.contents));
    assert!((m.rotation - 1.0).abs() < 1e-9);
}

/// Such a program scales the lines with their block reference, or gives them another style.
#[test]
fn lines_scaled_or_restyled_without_their_record_keep_their_look() {
    let look = |changes: &[(&str, &str, &str)]| {
        changes.iter().fold(lines_file(), |file, (text, height, style)| {
            let from = format!("40\n2\n1\n{text}\n7\nStandard\n");
            assert!(file.contains(&from));
            file.replace(&from, &format!("40\n{height}\n1\n{text}\n7\n{style}\n"))
        })
    };
    let d = read(&look(&[("NORTH", "4", "Standard"), ("WELL 7", "4", "Standard")]));
    let label = &attributes(&d)[0];
    let m = &label.multiline.as_ref().expect("multiline").mtext;
    assert_eq!((label.text.height, m.height, m.contents.as_str()), (4.0, 4.0, "{\\C1;NORTH}\\PWELL 7"));
    assert!(m.insert.y < 56.0, "it hangs from its first line: {}", m.insert.y);
    let d = read(&look(&[("NORTH", "2", "Notes"), ("WELL 7", "2", "Notes")]));
    assert_eq!(attributes(&d)[0].multiline.as_ref().expect("multiline").mtext.style, "Notes");
    // One attribute has not both.
    for second in [("WELL 7", "4", "Standard"), ("WELL 7", "2", "Notes")] {
        let d = read(&look(&[second]));
        assert_eq!(texts(&d), [("LABEL_001", "NORTH"), ("LABEL_002", "WELL 7"), ("ROOM", "B2")]);
    }
    // Heights set in the text are no change, when each line has that of its own part.
    let coded = |first: &str, second: &str| {
        let file = look(&[("NORTH", first, "Standard"), ("WELL 7", second, "Standard")]);
        file.replace("{\\C1;NORTH}", "{\\H2x;NORTH}")
    };
    for (first, second) in [("2", "4"), ("2", "2"), ("4", "4")] {
        let d = read(&coded(first, second));
        assert_eq!(texts(&d), [("LABEL_001", "NORTH"), ("LABEL_002", "WELL 7"), ("ROOM", "B2")], "{first} and {second}");
        assert_eq!(attributes(&d)[0].text.height.to_string(), first);
    }
    let mut d = read(&coded("4", "2"));
    let label = &attributes(&d)[0];
    assert_eq!((label.text.height, label.multiline.as_ref().expect("multiline").mtext.height), (2.0, 2.0));
    edit(&mut d, |a| {
        let m = &mut a.multiline.as_mut().unwrap().mtext;
        (m.height, m.style) = (3.0, "Notes".into());
    });
    let file = saved(&d, Version::R2013);
    let lines = records_of(&file, "ATTRIB");
    let tall = |text: &str| lines.iter().find(|r| values(r, "1") == [text]).map(|r| values(r, "40")[0].parse::<f64>().unwrap());
    assert_eq!((tall("NORTH"), tall("WELL 7")), (Some(6.0), Some(3.0)));
    let again = read(&file);
    let [m, was] = [&again, &d].map(|d| &attributes(d)[0].multiline.as_ref().expect("multiline").mtext);
    assert_eq!((m.height, &m.style, &m.contents), (was.height, &was.style, &was.contents));
}

#[test]
fn a_file_before_2018_has_the_lines_and_their_record() {
    let mut d = read(&lines_file());
    // Wrapped, turned and masked, with characters MTEXT and a line of text write differently.
    edit(&mut d, |a| {
        a.text.rotation = std::f64::consts::FRAC_PI_2;
        a.modes.lock_position = true;
        let m = a.multiline.as_mut().unwrap();
        m.mtext.contents = "{\\C1;NORTH} FIELD \\{A\\}\\P\\S1/2; WELL".into();
        m.mtext.width = 14.0;
        m.mtext.rotation = std::f64::consts::FRAC_PI_2;
        m.mtext.background = Some(cadcraft_doc::MTextBackground { mask: 1, color: Some(cadcraft_color::Color::Index(2)), scale: 1.25 });
        m.read_as = cadcraft_fonts::plain_mtext(&m.mtext.contents);
        a.text.value = m.read_as.clone();
    });
    for version in [Version::R2007, Version::R2013] {
        let text = saved(&d, version);
        assert!(records_of(&text, "ATTRIB").iter().chain(&records_of(&text, "ATTDEF")).all(|r| values(r, "101").is_empty()), "2018's form");
        let mut lines = records_of(&text, "ATTRIB");
        assert_eq!(values(&lines.pop().unwrap(), "2"), ["ROOM"]);
        assert!(lines.len() > 2, "more lines than paragraphs: the text is wrapped");
        for (n, line) in lines.iter().enumerate() {
            assert_eq!(values(line, "2"), [format!("LABEL_{:03}", n + 1)]);
            assert_eq!(values(line, "280").last(), Some(&"1"), "locked");
        }
        let shown: String = lines.iter().flat_map(|r| values(r, "1")).collect::<Vec<_>>().join(" ");
        assert_eq!(shown, "NORTH FIELD {A} 1/2 WELL", "{version:?}");
        // The text runs up, so each line is to the right of the one before, level with it.
        let place = |n: usize| [10, 20].map(|c: i32| values(&lines[n], &c.to_string())[0].parse::<f64>().unwrap());
        assert!(place(0)[0] < place(1)[0] && place(1)[0] < place(2)[0]);
        assert!((place(0)[1] - place(2)[1]).abs() < 1e-9);
        // The record names the other lines, whose handles are theirs alone.
        let handles: Vec<&str> = lines.iter().flat_map(|r| values(r, "5")).collect();
        let xrecords = records_of(&text, "XRECORD");
        let record = xrecords.iter().find(|r| values(r, "2") == ["LABEL"] && values(r, "340").len() + 1 == lines.len()).expect("the record");
        assert_eq!(values(record, "340"), handles[1..]);
        let all: Vec<&str> = text.lines().collect();
        assert_eq!(all.as_chunks().0.iter().filter(|[code, value]| code.trim() == "5" && *value == handles[1]).count(), 1);

        let again = read(&text);
        assert_eq!(attributes(&again), attributes(&d), "{version:?}");
        assert_eq!(definitions(&again), definitions(&d), "{version:?}");
    }
}

/// The records of other programs in the first line's extension dictionary stay there.
#[test]
fn the_extension_dictionary_keeps_its_other_entries() {
    let own = "3\nACME_DATA\n360\n703\n";
    let file = lines_file().replace("3\nACAD_MLATT\n360\n701\n", &format!("{own}3\nACAD_MLATT\n360\n701\n")).replace(
        "5\n702\n330\n70\n100\nAcDbXrecord\n280\n1\n",
        "5\n703\n330\n70\n100\nAcDbXrecord\n280\n1\n1\nacme text\n0\nXRECORD\n5\n702\n330\n70\n100\nAcDbXrecord\n280\n1\n102\nACME_GROUP\n70\n5\n",
    );
    let mut text = file;
    for version in [Version::R2013, Version::R2013, Version::R2018, Version::R2013] {
        let d = read(&text);
        assert_eq!(texts(&d), [("LABEL", "NORTH\nWELL 7"), ("ROOM", "B2")]);
        text = saved(&d, version);
        for kept in ["ACME_DATA", "acme text", "ACME_GROUP"] {
            assert_eq!(text.lines().filter(|l| *l == kept).count(), 1, "{kept} in {version:?}");
        }
        // The attribute's and the definition's.
        let height = if version == Version::R2018 { 0 } else { 2 };
        assert_eq!(text.lines().filter(|l| *l == "ACAD_MATT_HEIGHT").count(), height, "{version:?}");
        // One that a 2018 file has too is written once.
        if version == Version::R2018 {
            text = text.replace("\r\n", "\n");
            assert!(text.contains("102\nACME_GROUP\n"));
            text = text.replace("102\nACME_GROUP\n", "102\nACAD_MATT_HEIGHT\n140\n9\n102\nACME_GROUP\n");
        }
    }
}

/// A handle another program keeps that names nothing (group 320) still names nothing in the file
/// written: no line and no record gets that number.
#[test]
fn a_kept_handle_of_nothing_names_no_line() {
    let file = |handle: &str| {
        let entry = "281\n1\n3\nACME\n350\n80\n0\nDICTIONARY\n5\n60\n";
        let record = format!("0\nXRECORD\n5\n80\n330\nC\n100\nAcDbXrecord\n280\n1\n320\n{handle}\n0\nDICTIONARY\n5\n70\n");
        lines_file().replace("281\n1\n0\nDICTIONARY\n5\n60\n", entry).replace("0\nDICTIONARY\n5\n70\n", &record)
    };
    let written = |handle: &str| records_of(&saved(&read(&file(handle)), Version::R2013), "ATTRIB");
    let second = written("FFFF0")[1].clone();
    assert_eq!(values(&second, "2"), ["LABEL_002"]);
    let taken = values(&second, "5")[0];
    let text = saved(&read(&file(taken)), Version::R2013);
    let kept = records_of(&text, "XRECORD").into_iter().find(|r| !values(r, "320").is_empty()).expect("the kept record");
    assert_eq!(values(&kept, "320"), [taken]);
    for kind in ["ATTDEF", "ATTRIB", "DICTIONARY", "XRECORD"] {
        assert!(records_of(&text, kind).iter().all(|r| values(r, "5") != [taken]), "{kind}");
    }
}

/// A damaged record takes no attribute away that is not one of its lines.
#[test]
fn a_damaged_record_loses_no_attribute() {
    let all = [("LABEL_001", "NORTH"), ("LABEL_002", "WELL 7"), ("ROOM", "B2")];
    let label = ("LABEL", "NORTH\nWELL 7");
    let record = "340\n42\n10\n2\n20\n56";
    for (what, from, to, expected) in [
        ("no such record", "360\n701\n", "360\n7FF\n", all.to_vec()),
        ("no text", "1\n{\\C1;NORTH}\\PWELL 7\n", "", vec![label, all[2]]),
        ("no text height", "46\n0\n71\n7\n72\n5\n1\n{\\C1;NORTH}", "46\n0\n1\n{\\C1;NORTH}", vec![label, all[2]]),
        ("no tag", "40\n1\n2\nLABEL\n1\nEmbedded Object\n10\n2\n20\n56", "40\n1\n1\nEmbedded Object\n10\n2\n20\n56", all.to_vec()),
        ("no place", "Embedded Object\n10\n2\n20\n56\n", "Embedded Object\n", all.to_vec()),
        ("itself as a line", record, "340\n41\n10\n2\n20\n56", vec![label, all[1], all[2]]),
        ("another attribute as a line", record, "340\n43\n10\n2\n20\n56", vec![label, all[1], all[2]]),
        ("a line missing", "340\n42\n10\n2\n20\n56", "340\n4F\n10\n2\n20\n56", vec![label, all[1], all[2]]),
        ("a line missing with its handle", record, "340\n0\n10\n2\n20\n56", vec![label, all[1], all[2]]),
        ("a line counted and not named", record, "10\n2\n20\n56", vec![label, all[1], all[2]]),
        ("more lines counted than the file has", "70\n1\n340\n42\n10\n2\n20\n56", "70\n1000\n10\n2\n20\n56", all.to_vec()),
        ("the definition's line", record, "340\n32\n10\n2\n20\n56", vec![label, all[1], all[2]]),
        ("a line twice", record, "340\n42\n340\n42\n10\n2\n20\n56", vec![label, all[2]]),
    ] {
        let file = lines_file();
        assert!(file.contains(from), "{what}");
        let d = read(&file.replacen(from, to, 1));
        assert_eq!(texts(&d), expected, "{what}");
        // The definition is lines where the reference's attribute is.
        assert_eq!(definitions(&d).len(), if expected[0] == label { 1 } else { 2 }, "{what}");
        assert_eq!(texts(&read(&saved(&d, Version::R2013))), expected, "{what}, saved");
    }
}

/// Data that is not the attribute's alone, or that another program keeps with a line, stays.
#[test]
fn what_is_not_of_the_lines_stays() {
    let xdict = |at: &str| format!("102\n{{ACAD_XDICTIONARY\n360\n{at}\n102\n}}\n");
    let xdata = "1001\nACAD\n1000\nacme text\n";
    let group = "102\n{ACME\n1\nacme text\n102\n}\n";
    // Where the groups of the first and of the second line end.
    let (first_end, second_end) = ("280\n1\n0\nATTRIB\n5\n42\n", "280\n1\n0\nATTRIB\n5\n43\n");
    let second_flags = "LABEL_002\n70\n0\n280\n1\n0\nATTRIB\n";
    let second_text = "1\nWELL 7\n7\nStandard\n";
    let with_xdata = |end: &str| end.replace("280\n1\n", &format!("280\n1\n{xdata}"));
    let all = vec![("LABEL_001", "NORTH"), ("LABEL_002", "WELL 7"), ("ROOM", "B2")];
    let one = vec![("LABEL", "NORTH\nWELL 7"), ("ROOM", "B2")];
    let height = "102\nACAD_MATT_HEIGHT\n140\n2\n";
    let (room, second) = ("5\n43\n", "5\n42\n");
    let own_dictionary = "0\nDICTIONARY\n5\n70\n";
    let (root_end, root_with_entry) = ("281\n1\n0\nDICTIONARY\n5\n60\n", "281\n1\n3\nACME\n350\n80\n0\nDICTIONARY\n5\n60\n");
    let another_name = "0\nDICTIONARY\n5\n80\n330\nC\n100\nAcDbDictionary\n281\n1\n3\nACME_DATA\n360\n701\n";
    let second_record = dxf(&records("90", "43", 2, "42", 45.0, "B2\\PWELL 7"));
    let pointing = |at: &str| format!("0\nXRECORD\n5\n80\n330\nC\n100\nAcDbXrecord\n280\n1\n330\n{at}\n{own_dictionary}");
    let other_dictionary = "0\nDICTIONARY\n5\n80\n330\n42\n100\nAcDbDictionary\n280\n1\n281\n1\n3\nACME_DATA\n360\n801\n\
         0\nXRECORD\n5\n801\n330\n80\n100\nAcDbXrecord\n280\n1\n1\nacme text\n";
    for (what, changes, expected, kept) in [
        ("a dictionary two attributes name", vec![(room, room.to_string() + &xdict("70"))], &all, "ACAD_MLATT"),
        ("a record two dictionaries name", vec![("360\n601\n", "360\n701\n".into())], &all, "ACAD_MLATT"),
        ("a null handle", vec![(room, "5\n0\n".into()), ("340\n42\n", "340\n0\n340\n42\n".into())], &one, "B2"),
        (
            "a record another program names",
            vec![(root_end, root_with_entry.into()), (own_dictionary, another_name.to_string() + own_dictionary)],
            &all,
            "ACAD_MLATT",
        ),
        ("the first line's extended data", vec![(first_end, with_xdata(first_end))], &one, "acme text"),
        ("a record another object points to", vec![(root_end, root_with_entry.into()), (own_dictionary, pointing("701"))], &all, "ACAD_MLATT"),
        ("a line another object points to", vec![(root_end, root_with_entry.into()), (own_dictionary, pointing("42"))], &all, "ACAD_MLATT"),
        (
            "a line two attributes name",
            vec![(room, room.to_string() + &xdict("90")), (own_dictionary, second_record + own_dictionary)],
            &all,
            "ACAD_MLATT",
        ),
        ("a height two dictionaries name", vec![("360\n602\n", "360\n702\n".into())], &one, "ACAD_MATT_HEIGHT"),
        (
            "data with a line",
            vec![(second, second.to_string() + &xdict("80")), (own_dictionary, other_dictionary.to_string() + own_dictionary)],
            &all,
            "acme text",
        ),
        ("another line's layer", vec![(second, second.to_string() + "8\nACME\n")], &all, "ACME"),
        ("another line's colour", vec![(second, second.to_string() + "62\n3\n")], &all, "ACAD_MLATT"),
        ("another line's visibility", vec![(second_flags, second_flags.replacen("70\n0\n", "70\n1\n", 1))], &all, "ACAD_MLATT"),
        ("another line's width", vec![(second_text, format!("{second_text}41\n0.5\n"))], &all, "ACAD_MLATT"),
        ("another line's slant", vec![(second_text, format!("{second_text}51\n15\n"))], &all, "ACAD_MLATT"),
        ("another line's mirroring", vec![(second_text, format!("{second_text}71\n2\n"))], &all, "ACAD_MLATT"),
        ("another line's extended data", vec![(second_end, with_xdata(second_end))], &all, "acme text"),
        ("the record's extended data", vec![("44\n1\n0\nXRECORD\n5\n702\n", format!("44\n1\n{xdata}0\nXRECORD\n5\n702\n"))], &all, "acme text"),
        ("another program's group in the record", vec![("5\n701\n", format!("5\n701\n{group}"))], &all, "acme text"),
        ("another program's group in the dictionary", vec![("5\n70\n330\n", format!("5\n70\n{group}330\n"))], &all, "acme text"),
        ("the height's extended data", vec![(&(height.to_string() + "0\nENDSEC\n"), format!("{height}{xdata}0\nENDSEC\n"))], &one, "acme text"),
    ] {
        let mut file = lines_file();
        for (from, to) in changes {
            assert_eq!(file.matches(from).count(), 1, "{what}: {from}");
            file = file.replace(from, &to);
        }
        let d = read(&file);
        assert_eq!(&texts(&d), expected, "{what}");
        for version in [Version::R2013, Version::R2018] {
            let text = saved(&d, version);
            assert!(text.lines().any(|l| l == kept), "{what}: {kept} in {version:?}");
            assert_eq!(&texts(&read(&text)), expected, "{what} in {version:?}");
        }
    }
    // A height two dictionaries name is not written over.
    let shared = lines_file().replace("360\n602\n", "360\n702\n").replace(height, "102\nACAD_MATT_HEIGHT\n140\n9\n");
    let text = saved(&read(&shared), Version::R2013);
    assert!(records_of(&text, "XRECORD").iter().any(|r| values(r, "140").iter().any(|h| h.parse() == Ok(9.0))));
    // A dictionary with a group alone is not saved, but the lines of the open drawing stay.
    let other = format!("0\nDICTIONARY\n5\n80\n{group}330\n42\n100\nAcDbDictionary\n281\n1\n{own_dictionary}");
    let file = lines_file().replacen(second, &(second.to_string() + &xdict("80")), 1).replacen(own_dictionary, &other, 1);
    assert_eq!(texts(&read(&file)), all);
}

/// ATTSYNC finds a reference's values by the definition's tags, so with one of the two read as one
/// attribute and the other as lines it lost the reference's text.
#[test]
fn a_definition_and_its_references_are_joined_together() {
    let coloured = |handle: &str| lines_file().replacen(&format!("5\n{handle}\n"), &format!("5\n{handle}\n62\n1\n"), 1);
    for (what, file) in [("the definition's lines differ", coloured("32")), ("the reference's lines differ", coloured("42"))] {
        let d = read(&file);
        let defined: Vec<&str> = definitions(&d).iter().map(|a| a.tag.as_str()).collect();
        assert_eq!(defined, ["LABEL_001", "LABEL_002"], "{what}");
        assert_eq!(texts(&d), [("LABEL_001", "NORTH"), ("LABEL_002", "WELL 7"), ("ROOM", "B2")], "{what}");
    }
}

/// With two attributes of one tag, ATTSYNC gave the one the other's text.
#[test]
fn lines_beside_an_attribute_with_their_tag_stay_lines() {
    let own = |kind, handle, owner, text| dxf(&line(kind, handle, owner, "", "Label", text, 0.0));
    let (definition, attribute) = (own("ATTDEF", "33", "1D", "DEFAULT"), own("ATTRIB", "46", "40", "UNIQUE"));
    let with = |record: &str, end: &str| lines_file().replacen(end, &format!("{record}{end}"), 1);
    let (in_block, in_reference) = (with(&definition, "0\nENDBLK\n"), with(&attribute, "0\nSEQEND\n"));
    for (what, file) in [("the definition", in_block), ("the reference", in_reference)] {
        let d = read(&file);
        let defined: Vec<&str> = definitions(&d).iter().map(|a| a.tag.as_str()).collect();
        assert_eq!(defined[..2], ["LABEL_001", "LABEL_002"], "{what}");
        assert_eq!(texts(&d)[..2], [("LABEL_001", "NORTH"), ("LABEL_002", "WELL 7")], "{what}");
    }
}

/// A program that does not know the record can rename a line; the record's tag is then the old one.
#[test]
fn a_renamed_first_line_keeps_its_tag() {
    let file = lines_file();
    let (at, _) = file.match_indices("2\nLABEL_001\n").nth(1).expect("the reference's first line");
    let renamed = format!("{}{}", &file[..at], file[at..].replacen("LABEL_001", "SITE", 1));
    let d = read(&renamed);
    assert_eq!(texts(&d), [("SITE", "NORTH"), ("LABEL_002", "WELL 7"), ("ROOM", "B2")]);
    assert_eq!(texts(&read(&saved(&d, Version::R2013))), texts(&d), "saved");
}

/// Text that differs from its lines in how it is written only, and is far from the first one
/// because it is tall or because lines are missing, was not edited and not moved.
#[test]
fn an_unedited_text_keeps_its_format_and_place() {
    let blank = "\\P".repeat(12);
    for (what, first, second, height, handle, contents, y) in [
        ("tall lines", "A", "B", 18, "42", "{\\H9x;A}\\P{\\H9x;B}".to_string(), 26.0),
        ("missing lines", "NORTH", "WELL 7", 2, "4F", format!("{{\\C1;NORTH}}{blank}WELL 7"), 16.0),
        ("a character by its code", "\\M+5BCFE", "WELL 7", 2, "42", "{\\C1;\\M+5BCFE}\\PWELL 7".to_string(), 56.0),
    ] {
        let file = lines_file()
            .replace("40\n2\n1\nNORTH\n7\n", &format!("40\n{height}\n1\n{first}\n7\n"))
            .replace("40\n2\n1\nWELL 7\n7\n", &format!("40\n{height}\n1\n{second}\n7\n"))
            .replace("340\n42\n", &format!("340\n{handle}\n"))
            .replace("Embedded Object\n10\n2\n20\n56\n", &format!("Embedded Object\n10\n2\n20\n{y}\n"))
            .replace("\n{\\C1;NORTH}\\PWELL 7\n", &format!("\n{contents}\n"));
        let d = read(&file);
        let m = &attributes(&d)[0].multiline.as_ref().expect(what).mtext;
        let contents = contents.replace("\\M+5BCFE", "件");
        assert_eq!((m.contents.as_str(), m.insert.y), (contents.as_str(), y), "{what}");
    }
}

/// A DWG before 2018 has the lines too.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn the_lines_of_a_dwg_are_read_as_one_attribute() {
    // Under another key acadrust leaves the lines alone, and writes them to the DWG as they are.
    let file = lines_file().replace("ACAD_MLATT", "ACAD_LATER");
    let mut doc = acadrust::DxfReader::from_reader(std::io::Cursor::new(file.into_bytes())).unwrap().read().unwrap();
    for o in doc.objects.values_mut() {
        if let acadrust::objects::ObjectType::Dictionary(d) = o {
            for (key, _) in d.entries.iter_mut().filter(|(k, _)| k == "ACAD_LATER") {
                *key = "ACAD_MLATT".into();
            }
        }
    }
    let dwg = acadrust::DwgWriter::write_to_vec(&doc).unwrap();
    cadcraft_io::dwg_worker::allow_in_process();
    let d = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert_eq!(texts(&d), [("LABEL", "NORTH\nWELL 7"), ("ROOM", "B2")]);
    assert_eq!(attributes(&d)[0].multiline.as_ref().unwrap().mtext.contents, "{\\C1;NORTH}\\PWELL 7");
    assert_eq!(definitions(&d).len(), 1);
}
