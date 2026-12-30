//! An unedited MULTILEADER keeps the groups of its own the model does not hold (text
//! attachment, landing gap, …) through a save, with its style and text style pointed at the
//! records the saved file has (#4182). The writer wrote them from the model, which lacks them:
//! an underlined multileader (attachment 6) came back with attachment 0.

use cadcraft_doc::*;
use cadcraft_geom::Vec3;

/// Bottom of the top line, no underline: the model saves such a text as 0, so a 7 is from the kept groups.
const ATTACHMENT: i64 = 7;
const LANDING_GAP: f64 = 0.1234;

fn save(d: &Drawing) -> String {
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false };
    String::from_utf8(cadcraft_io::write_with(d, "x.dxf", &opts).unwrap()).unwrap()
}

/// Every record of a DXF text as (type, groups after it).
fn records(text: &str) -> Vec<(String, Vec<(i32, String)>)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out: Vec<(String, Vec<(i32, String)>)> = Vec::new();
    for p in lines.chunks(2).filter(|p| p.len() == 2) {
        let code = p[0].parse::<i32>().unwrap_or(-1);
        if code == 0 {
            out.push((p[1].to_string(), Vec::new()));
        } else if let Some(last) = out.last_mut() {
            last.1.push((code, p[1].to_string()));
        }
    }
    out
}

fn record<'a>(recs: &'a [(String, Vec<(i32, String)>)], kind: &str) -> &'a [(i32, String)] {
    recs.iter().find(|(k, _)| k == kind).map(|(_, g)| g.as_slice()).unwrap_or(&[])
}

/// A drawing whose saved text is then patched: the multileader's own text attachment and landing
/// gap are set to values the model has no field for.
fn patched_source() -> String {
    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "Notes".into(), ..TextStyle::default() });
    d.mleader_styles.push(MLeaderStyle { name: "Callout".into(), arrow_size: 0.3, ..MLeaderStyle::default() });
    let m = MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 0.0)]],
        landing: Vec3::new(5.0, 4.0, 0.0),
        dogleg: 0.75,
        text: Some(MText {
            insert: Vec3::new(5.9, 4.0, 0.0),
            height: 0.4,
            width: 6.0,
            attach: 4,
            rotation: 0.0,
            style: "Notes".into(),
            contents: "UNDERLINED".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
        style: "Callout".into(),
        arrow_size: 0.3,
        spline: false,
        block: None,
        underline: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m)).unwrap();
    patch(&save(&d))
}

/// A saved text with the multileader's attachments and landing gap set to values of their own.
fn patch(text: &str) -> String {
    // Patch the MULTILEADER record: context left/right attachment (174/175) and entity-level
    // attachment (173/95) to [`ATTACHMENT`], the landing gap (145) to a value of its own.
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    // The entity's own record, not the class of the same name in the CLASSES section.
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    let end = start + lines[start..].iter().position(|l| l.trim() == "ENDSEC").unwrap();
    for i in (start..end).filter(|i| (i - start) % 2 == 1) {
        let code = lines[i].trim().to_string();
        if matches!(code.as_str(), "174" | "175" | "173" | "95") {
            lines[i + 1] = ATTACHMENT.to_string();
        } else if code == "145" {
            lines[i + 1] = LANDING_GAP.to_string();
        }
    }
    lines.join("\n") + "\n"
}

fn edit_mleader(d: &mut Drawing, f: impl FnOnce(&mut MLeader)) {
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::MLeader(_))).map(|e| e.handle).unwrap();
    d.modify_entity(h, |e| {
        if let EntityKind::MLeader(m) = &mut e.kind {
            f(m);
        }
    })
    .unwrap();
}

fn numbers(g: &[(i32, String)], code: i32) -> Vec<f64> {
    g.iter().filter(|(c, _)| *c == code).filter_map(|(_, v)| v.parse().ok()).collect()
}

#[test]
fn kept_groups_have_their_own_version_and_do_not_go_to_an_older_one() {
    let d = cadcraft_io::read_dxf(patched_source().as_bytes()).unwrap();
    assert_eq!(d.foreign.kept_version.as_deref(), Some("AC1032"), "the version the groups were read from");
    // To a version older than that, the groups are not written: the model's values are.
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2010), binary: false };
    let text = String::from_utf8(cadcraft_io::write_with(&d, "x.dxf", &opts).unwrap()).unwrap();
    let recs = records(&text);
    let g = record(&recs, "MULTILEADER");
    assert!(!numbers(g, 174).is_empty(), "the multileader is written, with an attachment of the model's");
    assert_ne!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "the kept attachment stays out of an older version");
}

/// A multileader that is annotative when read is brought to paper size, so the file's groups,
/// written at its scale, are not the model's: it falls back to the written values, also once it
/// stops being annotative.
#[test]
fn a_multileader_annotative_when_read_keeps_no_groups() {
    let mut d = cadcraft_io::read_dxf(patched_source().as_bytes()).unwrap();
    let scale = d.anno_scale("1:10").cloned().unwrap();
    d.header.set_str("CANNOSCALE", "1:10");
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::MLeader(_))).map(|e| e.handle).unwrap();
    d.modify_entity(h, |e| set_annotative(e, true, &scale)).unwrap();
    // The file as another program has it: written at 1:10, with values of its own.
    let mut read = cadcraft_io::read_dxf(patch(&save(&d)).as_bytes()).unwrap();
    let h = read.model.iter().find(|e| matches!(e.kind, EntityKind::MLeader(_))).map(|e| e.handle).unwrap();
    read.modify_entity(h, |e| {
        assert!(is_annotative(e), "read as annotative");
        set_annotative(e, false, &scale);
    })
    .unwrap();
    let recs = records(&save(&read));
    let g = record(&recs, "MULTILEADER");
    assert!(!numbers(g, 174).is_empty(), "the multileader is written");
    assert_ne!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "written from the model");
}

#[test]
fn an_unedited_multileader_keeps_attachment_and_landing_gap() {
    let d = cadcraft_io::read_dxf(patched_source().as_bytes()).unwrap();
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_eq!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "context left attachment");
    assert_eq!(numbers(g, 175).first(), Some(&(ATTACHMENT as f64)), "context right attachment");
    assert_eq!(numbers(g, 173).first(), Some(&(ATTACHMENT as f64)), "entity left attachment");
    assert_eq!(numbers(g, 95).first(), Some(&(ATTACHMENT as f64)), "entity right attachment");
    assert_eq!(numbers(g, 145), vec![LANDING_GAP], "landing gap");
}

#[test]
fn kept_groups_point_at_the_records_of_the_saved_file() {
    let mut d = cadcraft_io::read_dxf(patched_source().as_bytes()).unwrap();
    // Records ahead of the ones the multileader names move their handles in the saved file.
    d.text_styles.insert(0, TextStyle { name: "Ahead".into(), ..TextStyle::default() });
    d.mleader_styles.insert(0, MLeaderStyle { name: "AheadStyle".into(), ..MLeaderStyle::default() });
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_eq!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "the groups are the kept ones");
    let handle_of = |kind: &str, name_code: i32, name: &str| {
        recs.iter()
            .filter(|(k, _)| k == kind)
            .find(|(_, g)| g.iter().any(|(c, v)| *c == name_code && v.eq_ignore_ascii_case(name)))
            .and_then(|(_, g)| g.iter().find(|(c, _)| *c == 5).map(|(_, v)| v.clone()))
            .unwrap()
    };
    let text_style = handle_of("STYLE", 2, "Notes");
    // A multileader style is named by the key of its dictionary entry (3), then its handle.
    let mleader_style = recs
        .iter()
        .filter(|(k, _)| k == "DICTIONARY")
        .find_map(|(_, g)| {
            let at = g.iter().position(|(c, v)| *c == 3 && v.eq_ignore_ascii_case("Callout"))?;
            g.get(at + 1).filter(|(c, _)| matches!(c, 350 | 360)).map(|(_, v)| v.clone())
        })
        .unwrap();
    let pointers: Vec<&str> = g.iter().filter(|(c, _)| matches!(c, 340 | 343)).map(|(_, v)| v.as_str()).collect();
    assert!(pointers.contains(&text_style.as_str()), "text style handle {text_style} among {pointers:?}");
    assert!(pointers.contains(&mleader_style.as_str()), "multileader style handle {mleader_style} among {pointers:?}");
    // And it reads back as the same style names.
    let back = cadcraft_io::read_dxf(save(&d).as_bytes()).unwrap();
    let m = back.model.iter().find_map(|e| if let EntityKind::MLeader(m) = &e.kind { Some(m) } else { None }).unwrap();
    assert_eq!(m.style, "Callout");
    assert_eq!(m.text.as_ref().map(|t| t.style.as_str()), Some("Notes"));
}

#[test]
fn changing_the_multileader_style_drops_the_landing_gap_it_made_stale() {
    let mut d = cadcraft_io::read_dxf(patched_source().as_bytes()).unwrap();
    // The multileader is as read; the style it names is what changed.
    d.mleader_styles.iter_mut().find(|s| s.name == "Callout").unwrap().landing_gap = 0.5;
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_eq!(numbers(g, 145), vec![0.5], "the style's landing gap, not the one read");
}

#[test]
fn changing_the_text_style_of_a_multileader_drops_the_groups_it_made_stale() {
    let mut d = cadcraft_io::read_dxf(patched_source().as_bytes()).unwrap();
    // The multileader is as read; the text style its text names is what changed.
    d.text_styles.by_name_mut("Notes").unwrap().width_factor = 2.0;
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_ne!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "written from the model, not the groups read");
}

#[test]
fn changing_the_text_style_of_the_multileader_style_drops_the_groups_it_made_stale() {
    let mut d = cadcraft_io::read_dxf(patched_source().as_bytes()).unwrap();
    let style = d.mleader_styles.iter().find(|s| s.name == "Callout").unwrap().text_style.clone();
    d.text_styles.by_name_mut(&style).unwrap().width_factor = 2.0;
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_ne!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "written from the model, not the groups read");
}

#[test]
fn a_pointer_that_is_no_handle_is_not_written_as_null() {
    let source = patched_source();
    let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    let at = (start..lines.len()).find(|&i| (i - start) % 2 == 1 && lines[i].trim() == "340").unwrap();
    lines[at + 1] = "NOT-A-HANDLE".to_string();
    let d = cadcraft_io::read_dxf((lines.join("\n") + "\n").as_bytes()).unwrap();
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_ne!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "written from the model, whose pointers are real");
    assert!(g.iter().filter(|(c, _)| *c == 340).all(|(_, v)| v != "0"), "no null style pointer: {g:?}");
}

#[test]
fn an_edited_multileader_is_written_from_the_model() {
    let mut d = cadcraft_io::read_dxf(patched_source().as_bytes()).unwrap();
    edit_mleader(&mut d, |m| m.dogleg += 1.0);
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_ne!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "the model's attachment, not the stale one");
    assert_ne!(numbers(g, 145), vec![LANDING_GAP]);
}

fn block_leader(base: Vec3) -> Drawing {
    let mut d = Drawing::new_metric();
    let mut blk = Block::new("TAG");
    blk.base = base;
    blk.entities.push(Entity::new(Handle(0x100), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 1.0, 0.0) })));
    d.blocks.insert(blk.name.clone(), std::sync::Arc::new(blk));
    let m = MLeader {
        leaders: vec![vec![Vec3::ZERO, Vec3::new(5.0, 5.0, 0.0)]],
        landing: Vec3::new(10.0, 0.0, 0.0),
        dogleg: 1.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 1.0,
        spline: false,
        block: Some(Insert {
            block: "TAG".into(),
            insert: Vec3::new(11.0, 0.0, 2.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
        underline: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m)).unwrap();
    d
}

#[test]
fn changing_the_base_of_the_content_block_drops_the_matrix_it_made_stale() {
    let new_base = Vec3::new(3.0, 4.0, 1.0);
    // A landing gap the model has no field for marks whether the kept groups are written.
    let mut lines: Vec<String> = save(&block_leader(Vec3::ZERO)).lines().map(str::to_string).collect();
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    let end = start + lines[start..].iter().position(|l| l.trim() == "ENDSEC").unwrap();
    let at: Vec<usize> = (start..end).filter(|i| (i - start) % 2 == 1 && lines[*i].trim() == "145").collect();
    for i in at {
        lines[i + 1] = LANDING_GAP.to_string();
    }
    let mut d = cadcraft_io::read_dxf((lines.join("\n") + "\n").as_bytes()).unwrap();
    let kept = numbers(record(&records(&save(&d)), "MULTILEADER"), 145);
    assert_eq!(kept, vec![LANDING_GAP], "unedited, the kept groups are written");
    // The multileader is as read; the block it names is what changed.
    std::sync::Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).base = new_base;
    let got = numbers(record(&records(&save(&d)), "MULTILEADER"), 47);
    let want = numbers(record(&records(&save(&block_leader(new_base))), "MULTILEADER"), 47);
    assert_eq!(got.len(), 16);
    assert_eq!(got, want, "the matrix of the current block base, not the one read");
}

#[test]
fn a_pointer_at_a_record_of_the_wrong_kind_is_not_repointed() {
    // The source's text style pointer (343) names a linetype: a record this group never names.
    // Re-pointing it by the kind of what it names would write a linetype's handle as a text style.
    let source = patched_source();
    let ltype = record_of(&source, "LTYPE");
    let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    let end = start + lines[start..].iter().position(|l| l.trim() == "ENDSEC").unwrap();
    let at: Vec<usize> = (start..end).filter(|i| (i - start) % 2 == 1 && lines[*i].trim() == "343").collect();
    assert!(!at.is_empty(), "the multileader has a text style pointer");
    for i in at {
        lines[i + 1] = ltype.clone();
    }
    let d = cadcraft_io::read_dxf((lines.join("\n") + "\n").as_bytes()).unwrap();
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_ne!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "written from the model, not the kept groups");
    let text_style = recs
        .iter()
        .find(|(k, g)| k == "STYLE" && g.iter().any(|(c, v)| *c == 2 && v == "Notes"))
        .and_then(|(_, g)| g.iter().find(|(c, _)| *c == 5))
        .map(|(_, v)| v.clone())
        .unwrap();
    let pointed: Vec<&str> = g.iter().filter(|(c, _)| *c == 343).map(|(_, v)| v.as_str()).collect();
    assert!(!pointed.is_empty() && pointed.iter().all(|v| *v == text_style), "text style pointers {pointed:?}, the style is {text_style}");
}

/// The handle (group 5) of the first record of `kind` in a DXF text.
fn record_of(text: &str, kind: &str) -> String {
    let recs = records(text);
    recs.iter().find(|(k, _)| k == kind).and_then(|(_, g)| g.iter().find(|(c, _)| *c == 5)).map(|(_, v)| v.clone()).unwrap()
}

#[test]
fn an_arrowhead_pointer_at_a_linetype_is_not_repointed() {
    // An arrowhead (342) is a block: one naming a linetype is a source file's mistake, and the
    // kept groups are not written with the saved file's linetype in its place.
    let source = patched_source();
    let ltype = record_of(&source, "LTYPE");
    let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    // After the text style pointer (343), among the entity's own groups.
    let at = (start..lines.len()).find(|&i| (i - start) % 2 == 1 && lines[i].trim() == "343").unwrap();
    lines.splice(at + 2..at + 2, ["342".to_string(), ltype]);
    let d = cadcraft_io::read_dxf((lines.join("\n") + "\n").as_bytes()).unwrap();
    let recs = records(&save(&d));
    let g = record(&recs, "MULTILEADER");
    assert_ne!(numbers(g, 174).first(), Some(&(ATTACHMENT as f64)), "written from the model, not the kept groups");
}

// A record the reader names MLEADER takes the handle it shares with a block's MULTILEADER, which
// is renumbered: each keeps what its own record holds.
#[test]
fn a_block_multileader_and_an_mleader_record_of_its_handle_keep_their_own_groups() {
    let text = patched_source();
    let start = text.find("0\nMULTILEADER\n").unwrap();
    // The record ends at the next group 0, which the writer pads.
    let end = start + text[start..].find("  0\n").unwrap();
    let own = &text[start..end];
    let top = own.replacen("MULTILEADER", "MLEADER", 1).replace("UNDERLINED", "PLAIN");
    let block = format!("0\nBLOCK\n2\nB1\n70\n0\n10\n0\n20\n0\n30\n0\n{own}0\nENDBLK\n");
    let at = text.find("SECTION\n  2\nBLOCKS\n").unwrap();
    let blocks_end = at + text[at..].find("0\nENDSEC\n").unwrap();
    let patched = format!("{}{block}{}{top}{}", &text[..blocks_end], &text[blocks_end..start], &text[end..]);
    let d = cadcraft_io::read_dxf(patched.as_bytes()).unwrap();
    let recs = records(&save(&d));
    let entities = recs.iter().position(|(k, g)| k == "SECTION" && g.iter().any(|(_, v)| v == "ENTITIES")).unwrap();
    let outer = record(&recs[entities..], "MULTILEADER");
    let texts: Vec<&str> = outer.iter().filter(|(c, _)| *c == 304).map(|(_, v)| v.as_str()).collect();
    assert!(texts.contains(&"PLAIN") && !texts.contains(&"UNDERLINED"), "the top-level leader keeps its text: {texts:?}");
    let inner = record(&recs[..entities], "MULTILEADER");
    assert_eq!(numbers(inner, 174).first(), Some(&(ATTACHMENT as f64)), "the renumbered leader keeps its attachment");
}

/// The index of the value line of the first group `code` of the first multileader record that
/// comes after the line `after`.
fn value_after(lines: &[String], after: &str, code: &str) -> usize {
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    let from = start + lines[start..].iter().position(|l| l.trim() == after).unwrap();
    // `after` is a group code line: its value follows, then the next code.
    let pairs = (from + 2..lines.len() - 1).step_by(2);
    let end = pairs.clone().find(|&i| lines[i].trim() == "0").unwrap();
    pairs.take_while(|&i| i < end).find(|&i| lines[i].trim() == code).unwrap() + 1
}

/// Whether the saved multileader has the kept groups, told by its attachment.
fn kept(text: &str) -> bool {
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let recs = records(&save(&d));
    numbers(record(&recs, "MULTILEADER"), 174).first() == Some(&(ATTACHMENT as f64))
}

/// [`patched_source`] with group `code` naming a linetype inserted right after the line `after`
/// of the multileader record.
fn with_linetype_pointer(after: &str, code: i32) -> String {
    let source = patched_source();
    let ltype = record_of(&source, "LTYPE");
    let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    let at = start + lines[start..].iter().position(|l| l.trim() == after).unwrap() + 1;
    lines.splice(at..at, [code.to_string(), ltype]);
    lines.join("\n") + "\n"
}

// A group code names another kind of record at each level of the multileader's sections.
#[test]
fn a_linetype_where_a_level_names_another_kind_is_not_repointed() {
    for (after, code) in [("CONTEXT_DATA{", 340), ("CONTEXT_DATA{", 341), ("LEADER{", 340)] {
        assert!(!kept(&with_linetype_pointer(after, code)), "group {code} after {after}");
    }
    let source = patched_source();
    for kind in ["LTYPE", "STYLE"] {
        let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
        let style = value_after(&lines, "301", "340");
        lines[style] = record_of(&source, kind);
        assert!(!kept(&(lines.join("\n") + "\n")), "the entity's multileader style pointer names a {kind}");
    }
}

// The reader takes its groups from the whole record, the kept groups end at the xdata.
#[test]
fn a_multileader_with_groups_after_its_xdata_is_written_from_the_model() {
    let source = patched_source();
    let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    // After the context's closing pair, ahead of the entity's groups.
    let at = start + lines[start..].iter().position(|l| l.trim() == "301").unwrap() + 2;
    lines.splice(at..at, ["1001", "ACAD", "1000", "x"].map(str::to_string));
    assert!(!kept(&(lines.join("\n") + "\n")));
}

#[test]
fn a_leader_lines_own_linetype_is_repointed() {
    assert!(kept(&with_linetype_pointer("LEADER_LINE{", 340)));
}

#[test]
fn a_pointer_group_the_reference_does_not_list_is_not_repointed() {
    assert!(!kept(&with_linetype_pointer("CONTEXT_DATA{", 350)));
}

// Past the reader's caps the model lacks leaders the record holds.
#[test]
fn a_multileader_cut_at_a_reader_cap_is_written_from_the_model() {
    let source = patched_source();
    let lines: Vec<&str> = source.lines().collect();
    let start = (1..lines.len()).find(|&i| lines[i].trim() == "MULTILEADER" && lines[i - 1].trim() == "0").unwrap();
    let section = |open: &str, close: &str| {
        let from = start + lines[start..].iter().position(|l| l.trim() == open).unwrap() - 1;
        let to = from + lines[from..].iter().position(|l| l.trim() == close).unwrap() + 2;
        (from, to)
    };
    for (open, close, copies) in [("LEADER{", "303", 256), ("LEADER_LINE{", "305", 4096)] {
        let (from, to) = section(open, close);
        let mut patched = lines[..to].to_vec();
        for _ in 0..copies {
            patched.extend_from_slice(&lines[from..to]);
        }
        patched.extend_from_slice(&lines[to..]);
        assert!(!kept(&(patched.join("\n") + "\n")), "{copies} more {open} sections");
    }
}
