//! Multileaders are saved as native MULTILEADER entities (with their MLEADERSTYLE) and read
//! back as multileaders (#459), instead of being broken into LEADER + MTEXT / INSERT.

use cadcraft_doc::color::{Color, Rgb};
use cadcraft_doc::*;
use cadcraft_geom::Vec3;

/// Saved as 2007 DXF: older versions have no MULTILEADER (they get LEADER + MTEXT / INSERT).
fn roundtrip(d: &Drawing) -> (String, Drawing) {
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2007), binary: false };
    let text = String::from_utf8(cadcraft_io::write_with(d, "x.dxf", &opts).unwrap()).unwrap();
    let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    (text, back)
}

fn mleaders(d: &Drawing) -> Vec<&MLeader> {
    d.model.iter().filter_map(|e| if let EntityKind::MLeader(m) = &e.kind { Some(m) } else { None }).collect()
}

fn text_mleader() -> MLeader {
    MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 0.0)], vec![Vec3::new(1.0, -2.0, 0.0)]],
        landing: Vec3::new(5.0, 4.0, 0.0),
        dogleg: 0.75,
        text: Some(MText {
            insert: Vec3::new(5.9, 4.0, 0.0),
            height: 0.4,
            width: 6.0,
            attach: 4,
            rotation: 0.0,
            style: "Notes".into(),
            contents: "FIRST\\PSECOND".into(),
            line_spacing: 1.25,
            line_spacing_exact: true,
            columns: None,
            background: None,
        }),
        style: "Callout".into(),
        arrow_size: 0.3,
        spline: false,
        block: None,
    }
}

fn insert(block: &str, at: Vec3) -> Insert {
    Insert {
        block: block.into(),
        insert: at,
        scale: Vec3::new(2.0, 2.0, 1.0),
        rotation: 0.5,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    }
}

#[test]
fn text_multileader_survives_as_multileader() {
    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "Notes".into(), ..TextStyle::default() });
    d.mleader_styles.push(MLeaderStyle { name: "Callout".into(), arrow_size: 0.3, ..MLeaderStyle::default() });
    let m = text_mleader();
    d.add(&Space::Model, Common { layer: "0".into(), ..Common::default() }, EntityKind::MLeader(m.clone())).unwrap();
    let (text, back) = roundtrip(&d);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    assert!(lines.chunks(2).any(|p| p == ["0", "MULTILEADER"]), "a MULTILEADER entity is written");
    assert!(text.contains("AcDbMLeader"), "with its CLASS and subclass");
    assert!(!back.model.iter().any(|e| matches!(e.kind, EntityKind::Leader(_) | EntityKind::MText(_))), "no LEADER/MTEXT pieces");
    let got = mleaders(&back);
    assert_eq!(got.len(), 1);
    assert_eq!(*got[0], m, "same multileader after save and reopen");
    assert!(back.mleader_styles.iter().any(|s| s.name == "Callout" && s.arrow_size == 0.3));
}

#[test]
fn spline_leader_with_block_content_and_attributes() {
    let mut d = Drawing::new_metric();
    let mut blk = Block::new("BUBBLE");
    blk.entities.push(Entity::new(Handle(0x200), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 })));
    let tag_text = Text {
        insert: Vec3::new(-0.2, -0.1, 0.0),
        align_pt: None,
        height: 0.25,
        value: "?".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::default(),
        valign: VAlign::default(),
        backwards: false,
        upside_down: false,
    };
    blk.entities.push(Entity::new(
        Handle(0x201),
        EntityKind::AttDef(Attrib {
            tag: "NUM".into(),
            text: tag_text,
            invisible: false,
            constant: false,
            prompt: "Number".into(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        }),
    ));
    d.blocks.insert(blk.name.clone(), std::sync::Arc::new(blk));
    let mut ins = insert("BUBBLE", Vec3::new(12.0, 3.0, 0.0));
    // The attribute placed like its definition under the block reference.
    let blk = d.block("BUBBLE").unwrap().clone();
    let xf = ins.transform(blk.base.xy());
    let Some(EntityKind::AttDef(ad)) = blk.entities.iter().nth(1).map(|e| &e.kind) else { unreachable!() };
    let mut k = EntityKind::Text(ad.text.clone());
    k.transform(&xf);
    let EntityKind::Text(mut placed) = k else { unreachable!() };
    placed.value = "42".into();
    ins.attribs.push(Attrib {
        tag: "NUM".into(),
        text: placed,
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    });
    let m = MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 5.0, 0.0), Vec3::new(8.0, 4.0, 0.0)]],
        landing: Vec3::new(10.0, 3.0, 0.0),
        dogleg: 1.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 0.18,
        spline: true,
        block: Some(ins),
    };
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m.clone())).unwrap();
    let (_, back) = roundtrip(&d);
    assert!(!back.model.iter().any(|e| matches!(e.kind, EntityKind::Insert(_) | EntityKind::Leader(_))));
    let got = mleaders(&back);
    assert_eq!(got.len(), 1);
    let g = got[0];
    assert!(g.spline);
    assert_eq!(g.leaders, m.leaders);
    let b = g.block.as_ref().expect("block content");
    assert_eq!(b.block, "BUBBLE");
    assert_eq!(b.insert, Vec3::new(12.0, 3.0, 0.0));
    assert_eq!(b.scale, Vec3::new(2.0, 2.0, 1.0));
    assert!((b.rotation - 0.5).abs() < 1e-12);
    assert_eq!(b.attribs.len(), 1);
    assert_eq!(b.attribs[0].tag, "NUM");
    assert_eq!(b.attribs[0].text.value, "42");
    let want = &m.block.as_ref().unwrap().attribs[0].text;
    assert!((b.attribs[0].text.insert - want.insert).len() < 1e-9);
}

#[test]
fn multileader_without_leader_lines() {
    let mut d = Drawing::new_metric();
    let mut m = text_mleader();
    m.leaders.clear();
    m.dogleg = 0.0;
    m.style = "Standard".into();
    if let Some(t) = &mut m.text {
        t.insert = m.landing;
        t.attach = 1;
        t.style = "Standard".into();
    }
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m.clone())).unwrap();
    let (_, back) = roundtrip(&d);
    let got = mleaders(&back);
    assert_eq!(got.len(), 1);
    assert_eq!(*got[0], m);
}

#[test]
fn multileader_in_a_block_and_in_paper_space() {
    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "Notes".into(), ..TextStyle::default() });
    d.mleader_styles.push(MLeaderStyle { name: "Callout".into(), ..MLeaderStyle::default() });
    let m = text_mleader();
    let mut blk = Block::new("NOTE");
    blk.entities.push(Entity::new(Handle(0x300), EntityKind::MLeader(m.clone())));
    d.blocks.insert(blk.name.clone(), std::sync::Arc::new(blk));
    let layout = d.layouts[0].name.clone();
    d.add(&Space::Paper(layout.clone()), Common::default(), EntityKind::MLeader(m.clone())).unwrap();
    let (_, back) = roundtrip(&d);
    let in_block = back.block("NOTE").unwrap().entities.iter().filter(|e| matches!(&e.kind, EntityKind::MLeader(x) if *x == m)).count();
    assert_eq!(in_block, 1);
    let l = back.layouts.iter().find(|l| l.name == layout).unwrap();
    assert_eq!(l.entities.iter().filter(|e| matches!(&e.kind, EntityKind::MLeader(x) if *x == m)).count(), 1);
}

/// The text and the block attribute value of a drawing's multileaders.
fn strings(d: &Drawing) -> (String, String) {
    let all = mleaders(d);
    let text = all.iter().find_map(|m| m.text.as_ref()).unwrap().contents.clone();
    let value = all.iter().find_map(|m| m.block.as_ref()).unwrap().attribs[0].text.value.clone();
    (text, value)
}

/// A text multileader saying `text` and a block one whose attribute value is `value`.
fn leaders_saying(text: &str, value: &str) -> Drawing {
    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "Notes".into(), ..TextStyle::default() });
    let mut definition = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 0.25,
        value: "?".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::default(),
        valign: VAlign::default(),
        backwards: false,
        upside_down: false,
    };
    let attrib = |text: Text| Attrib {
        tag: "NUM".into(),
        text,
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let mut blk = Block::new("BUBBLE");
    blk.entities.push(Entity::new(Handle(0x201), EntityKind::AttDef(attrib(definition.clone()))));
    d.blocks.insert(blk.name.clone(), std::sync::Arc::new(blk));
    let mut ins = insert("BUBBLE", Vec3::new(12.0, 3.0, 0.0));
    definition.value = value.into();
    ins.attribs.push(attrib(definition));
    let mut said = text_mleader();
    said.text.as_mut().unwrap().contents = text.into();
    let mut blocked = text_mleader();
    blocked.text = None;
    blocked.block = Some(ins);
    for m in [said, blocked] {
        d.add(&Space::Model, Common::default(), EntityKind::MLeader(m)).unwrap();
    }
    d
}

/// Multileader text takes MTEXT's caret codes and an attribute value a single-line string's: `^J`
/// a line break (text only), `^I` a tab, `^ ` a caret. These codes are written back as they were
/// read (#4676).
#[test]
fn caret_codes_in_multileader_strings_are_read_and_written_back() {
    let (file, _) = roundtrip(&leaders_saying("TEXT_HERE", "VALUE_HERE"));
    for (text, shown, value, value_shown) in [
        ("FIRST LINE^JSECOND LINE", "FIRST LINE\nSECOND LINE", "PLAIN", "PLAIN"),
        ("10^ 2", "10^2", "2^ 3", "2^3"),
        ("A^IB^M^JC", "A\tB\r\nC", "A^IB", "A\tB"),
    ] {
        let edited = file.replacen("TEXT_HERE", text, 1).replacen("VALUE_HERE", value, 1);
        let d = cadcraft_io::read_dxf(edited.as_bytes()).unwrap();
        assert_eq!(strings(&d), (shown.to_string(), value_shown.to_string()), "{text}");
        let (again, _) = roundtrip(&d);
        for line in [text, value] {
            assert!(again.lines().any(|l| l == line), "{line} is written back");
        }
    }
}

/// A caret, a tab and a line break typed into multileader strings come back from a DXF and from a
/// DWG. The DWG converter gives a multileader's line break back as MTEXT's `\P`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn typed_carets_in_multileader_strings_survive_dxf_and_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let value = "2^3^I";
    // The converter drops the space of a caret followed by one, so only the DXF has that.
    for (name, text) in [("x.dxf", "10^2\ta^J\nNEXT ^ I"), ("x.dwg", "10^2\ta^J\nNEXT ^I")] {
        let d = leaders_saying(text, value);
        let back = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
        let (said, valued) = strings(&back);
        assert_eq!((said.replace("\\P", "\n"), valued), (text.to_string(), value.to_string()), "{name}");
    }
}

/// A DXF file with one entity record (`body`: group/value lines) in its ENTITIES section.
fn dxf_with(body: &str) -> String {
    format!("0\nSECTION\n2\nENTITIES\n0\nMULTILEADER\n5\nA0\n100\nAcDbEntity\n8\n0\n100\nAcDbMLeader\n{body}0\nENDSEC\n0\nEOF\n")
}

#[test]
fn foreign_multileader_with_two_landings() {
    // Two leader roots (left and right of the text), each with a line; MText content.
    let body = "\
270\n2\n300\nCONTEXT_DATA{\n40\n1.0\n10\n5.0\n20\n5.0\n30\n0.0\n41\n2.5\n140\n1.5\n290\n1\n304\nHELLO\n\
12\n6.0\n22\n5.0\n32\n0.0\n13\n1.0\n23\n0.0\n33\n0.0\n171\n1\n174\n2\n296\n0\n\
302\nLEADER{\n10\n5.0\n20\n5.0\n30\n0.0\n11\n1.0\n21\n0.0\n31\n0.0\n40\n0.5\n\
304\nLEADER_LINE{\n10\n0.0\n20\n0.0\n30\n0.0\n91\n0\n305\n}\n303\n}\n\
302\nLEADER{\n10\n20.0\n20\n5.0\n30\n0.0\n40\n0.5\n304\nLEADER_LINE{\n10\n25.0\n20\n0.0\n30\n0.0\n305\n}\n303\n}\n\
301\n}\n170\n1\n291\n1\n172\n2\n";
    let d = cadcraft_io::read_dxf(dxf_with(body).as_bytes()).unwrap();
    let got = mleaders(&d);
    assert_eq!(got.len(), 1);
    let m = got[0];
    assert_eq!(m.landing, Vec3::new(5.0, 5.0, 0.0));
    assert_eq!(m.dogleg, 0.5);
    assert_eq!(m.arrow_size, 1.5);
    assert_eq!(m.leaders, vec![vec![Vec3::ZERO], vec![Vec3::new(25.0, 0.0, 0.0), Vec3::new(20.0, 5.0, 0.0)]]);
    let t = m.text.as_ref().unwrap();
    assert_eq!(t.contents, "HELLO");
    assert_eq!(t.insert, Vec3::new(6.0, 5.0, 0.0));
    assert_eq!(t.height, 2.5);
    assert_eq!(t.attach, 4);
}

#[test]
fn hostile_multileaders_do_not_panic() {
    let many_lines: String = (0..10_000).map(|i| format!("304\nLEADER_LINE{{\n10\n{i}\n20\nnan\n30\n1e999\n")).collect();
    let many_roots: String = (0..2_000).map(|_| "302\nLEADER{\n10\n1e999\n").collect();
    let cases = [
        // Unterminated sections.
        "300\nCONTEXT_DATA{\n302\nLEADER{\n304\nLEADER_LINE{\n10\n1\n".to_string(),
        "300\nCONTEXT_DATA{\n".to_string(),
        // Closers without openers, attribute values without definitions, bad handles.
        "305\n}\n303\n}\n301\n}\n302\nlonely\n330\nZZZ\n302\nvalue\n340\n-1\n344\nFFFFFFFFFFFFFFFFFFFF\n172\n1\n".to_string(),
        // Garbage numbers and switches.
        "300\nCONTEXT_DATA{\n41\n-5\n140\nabc\n171\n99999999999\n290\n1\n296\n1\n16\n0\n26\n0\n301\n}\n170\n-7\n41\n-3\n".to_string(),
        format!("300\nCONTEXT_DATA{{\n302\nLEADER{{\n{many_lines}"),
        format!("300\nCONTEXT_DATA{{\n{many_roots}"),
    ];
    for body in &cases {
        let d = cadcraft_io::read_dxf(dxf_with(body).as_bytes()).unwrap();
        for m in mleaders(&d) {
            assert!(m.leaders.len() <= 4096);
            assert!(m.landing.x.is_finite() && m.landing.y.is_finite());
            assert!(m.leaders.iter().flatten().all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite()));
            assert!(m.dogleg.is_finite() && m.dogleg >= 0.0);
            if let Some(t) = &m.text {
                assert!((1..=9).contains(&t.attach) && t.height > 0.0);
            }
        }
        // And the result saves.
        let _ = cadcraft_io::write_dxf(&d);
    }
}

/// Through the DWG bridge (acadrust converts our DXF to DWG and back).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn multileader_through_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "Notes".into(), ..TextStyle::default() });
    d.mleader_styles.push(MLeaderStyle { name: "Callout".into(), arrow_size: 0.3, ..MLeaderStyle::default() });
    let m = text_mleader();
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m.clone())).unwrap();
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    let got = mleaders(&back);
    assert_eq!(got.len(), 1, "{:?}", back.model.iter().map(|e| e.kind.dxf_name()).collect::<Vec<_>>());
    assert_eq!(*got[0], m);
}

/// A drawing with one multileader `m`, read from a DXF that names `acadver` (none: no `$ACADVER`).
fn read_with(m: &MLeader, acadver: Option<&str>) -> Drawing {
    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "Notes".into(), ..TextStyle::default() });
    d.mleader_styles.push(MLeaderStyle { name: "Callout".into(), arrow_size: 0.3, ..MLeaderStyle::default() });
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m.clone())).unwrap();
    let (text, _) = roundtrip(&d);
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().position(|l| l.trim() == "$ACADVER").unwrap();
    let version: Vec<&str> = acadver.map_or_else(Vec::new, |v| vec![lines[at - 1], lines[at], lines[at + 1], v]);
    let file = [&lines[..at - 1], &version, &lines[at + 3..]].concat().join("\n") + "\n";
    let d = cadcraft_io::read_dxf(file.as_bytes()).unwrap();
    assert_eq!(mleaders(&d).len(), 1);
    d
}

/// `d` saved as `name` in version `v` and read back.
fn saved(d: &Drawing, name: &str, version: cadcraft_io::Version, binary: bool) -> Drawing {
    cadcraft_io::dwg_worker::allow_in_process();
    let bytes = cadcraft_io::write_with(d, name, &cadcraft_io::SaveOptions { version: Some(version), binary }).unwrap();
    cadcraft_io::read(&bytes, name).unwrap()
}

/// Whether the multileader of [`text_mleader`] is still one, of its style. If not, all it breaks
/// into has to be there: a LEADER for each of its two lines and the MTEXT.
fn whole(d: &Drawing) -> bool {
    let count = |is: fn(&EntityKind) -> bool| d.model.iter().filter(|e| is(&e.kind)).count();
    let pieces = (count(|k| matches!(k, EntityKind::Leader(_))), count(|k| matches!(k, EntityKind::MText(_))));
    let one = matches!(mleaders(d)[..], [m] if m.style == "Callout");
    let styles: Vec<_> = mleaders(d).iter().map(|m| &m.style).collect();
    assert_eq!(pieces, if one { (0, 0) } else { (2, 1) }, "LEADERs and MTEXTs beside multileaders of styles {styles:?}");
    assert!(one || styles.is_empty(), "{styles:?}");
    assert!(!one || d.mleader_styles.iter().any(|s| s.name == "Callout" && s.arrow_size == 0.3), "a multileader without its style");
    one
}

/// The file names a multileader is saved to: DWG where its bridge is built (#2526).
fn files() -> Vec<(&'static str, bool)> {
    let mut names = vec![("x.dxf", false), ("x.dxf", true)];
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        names.push(("x.dwg", false));
    }
    names
}

/// A drawing whose R2000 or 2004 file held multileaders keeps them when it is saved in that version
/// or a newer one, and gets LEADER + MTEXT in an older one or when its file names no version. So
/// does an R2000 DWG, which is written without the multileader's style.
#[test]
fn a_file_from_before_2007_that_held_multileaders_keeps_them() {
    use cadcraft_io::Version::{R2000, R2004, R2018};
    let m = text_mleader();
    let cases = [
        (Some("AC1015"), R2000, true),
        (Some("AC1015"), R2004, true),
        (Some("AC1015"), R2018, true),
        (Some("AC1018"), R2004, true),
        (Some("AC1018"), R2000, false),
        (Some("AC1032"), R2004, false),
        (None, R2000, false),
        // Before R2000 (R14): saved as R2000, the oldest version written.
        (Some("AC1014"), R2000, true),
    ];
    for (acadver, version, keeps) in cases {
        let d = read_with(&m, acadver);
        for (name, binary) in files() {
            let back = saved(&d, name, version, binary);
            let keeps = keeps && (name, version) != ("x.dwg", R2000);
            assert_eq!(whole(&back), keeps, "{acadver:?} saved as {version:?} {name}, binary {binary}");
            if keeps {
                // What that file gives is saved the same way again.
                assert!(whole(&saved(&back, name, version, binary)), "{acadver:?}, {version:?} {name}: the second time");
            }
        }
    }
}

/// The background behind a multileader's text is saved with it, a colour or the drawing window's.
#[test]
fn the_background_of_a_multileaders_text_is_kept() {
    use cadcraft_io::Version::{R2000, R2004, R2018};
    let backgrounds = [
        MTextBackground { mask: 1, color: Some(Color::Index(3)), scale: 1.25 },
        MTextBackground { mask: 1, color: Some(Color::True(Rgb(10, 120, 250))), scale: 2.0 },
        MTextBackground { mask: 3, color: None, scale: 1.5 },
    ];
    for bg in backgrounds {
        let mut m = text_mleader();
        m.text.as_mut().unwrap().background = Some(bg.clone());
        let d = read_with(&m, Some("AC1015"));
        for (name, binary) in files() {
            // An R2000 DWG gets the pieces; a multileader is in a 2004 one.
            for version in [if name == "x.dwg" { R2004 } else { R2000 }, R2018] {
                let back = saved(&d, name, version, binary);
                let got = mleaders(&back)[0].text.as_ref().unwrap().background.clone();
                assert_eq!(got.as_ref(), Some(&bg), "{version:?} {name}, binary {binary}");
            }
        }
    }
}

/// The size of that background is read within the limits it is written in.
#[test]
fn the_background_of_a_multileaders_text_has_a_scale_up_to_5() {
    let mut m = text_mleader();
    m.text.as_mut().unwrap().background = Some(MTextBackground { mask: 3, color: None, scale: 1.25 });
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common { layer: "0".into(), ..Common::default() }, EntityKind::MLeader(m)).unwrap();
    let text = roundtrip(&d).0.replace("\r\n", "\n");
    assert_eq!(text.matches("\n141\n1.25\n").count(), 1);
    for (file, read) in [("1.25", 1.25), ("9.0", 5.0), ("0.0", 1.5)] {
        let back = cadcraft_io::read_dxf(text.replace("\n141\n1.25\n", &format!("\n141\n{file}\n")).as_bytes()).unwrap();
        assert_eq!(mleaders(&back)[0].text.as_ref().unwrap().background.as_ref().map(|b| b.scale), Some(read), "{file}");
    }
}

/// The leaders a multileader becomes in a 2004 file, read back from DXF and from DWG. The DWG
/// bridge is unavailable on wasm and FreeBSD ARM64 (#2526); DXF still works.
fn leaders_in_2004(m: MLeader) -> Vec<Vec<Leader>> {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common { layer: "0".into(), ..Common::default() }, EntityKind::MLeader(m)).unwrap();
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2004), binary: false };
    let mut names = vec!["x.dxf"];
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        names.push("x.dwg");
    }
    let leaders = |name: &str| {
        let back = cadcraft_io::read(&cadcraft_io::write_with(&d, name, &opts).unwrap(), name).unwrap();
        back.model.iter().filter_map(|e| if let EntityKind::Leader(l) = &e.kind { Some(l.clone()) } else { None }).collect()
    };
    names.into_iter().map(leaders).collect()
}

/// A drawing made here gets no MULTILEADER before 2007: its leaders keep the landing line in front of the
/// text, on the text's side, and the multileader's arrowhead size.
#[test]
fn an_older_version_keeps_the_landing_and_the_arrow_size() {
    let near = |a: Vec3, b: Vec3| (a - b).len() < 1e-6;
    let m = text_mleader();
    let mut left = m.clone();
    left.text.as_mut().unwrap().insert.x = 4.0;
    for (m, end_x) in [(m, 5.75), (left, 4.25)] {
        for leaders in leaders_in_2004(m.clone()) {
            assert_eq!(leaders.len(), m.leaders.len());
            assert!(near(*leaders[0].vertices.last().unwrap(), Vec3::new(end_x, 4.0, 0.0)), "{:?}", leaders[0].vertices);
            for (l, arm) in leaders.iter().zip(&m.leaders) {
                assert!(l.arrow && near(l.vertices[0], arm[0]) && near(l.vertices[arm.len()], m.landing));
                let style = DimStyle::default().with_overrides(&l.overrides);
                assert!((style.arrow_size * style.scale - m.arrow_size).abs() < 1e-9, "{:?}", l.overrides);
                assert_eq!(l.overrides.get("leaderArrowBlock").and_then(|v| v.as_str()), Some(""), "closed filled: {:?}", l.overrides);
            }
        }
    }
}

/// A spline leader ends at the landing, which is a straight line of its own without an arrowhead.
#[test]
fn an_older_version_keeps_a_spline_leaders_landing_straight() {
    let mut m = text_mleader();
    m.spline = true;
    for leaders in leaders_in_2004(m.clone()) {
        let (curves, straight): (Vec<_>, Vec<_>) = leaders.iter().partition(|l| l.spline);
        assert_eq!((curves.len(), straight.len()), (m.leaders.len(), 1));
        assert!(curves.iter().all(|l| (*l.vertices.last().unwrap() - m.landing).len() < 1e-6));
        for l in &leaders {
            assert_eq!(l.overrides.get("leaderArrowBlock").and_then(|v| v.as_str()), Some(""), "closed filled: {:?}", l.overrides);
        }
        let [from, to] = straight[0].vertices[..] else { panic!("the landing is one line: {:?}", straight[0].vertices) };
        assert!(!straight[0].arrow);
        assert!((from - m.landing).len() < 1e-6 && (to - Vec3::new(5.75, 4.0, 0.0)).len() < 1e-6, "from the landing to the text: {from:?}, {to:?}");
    }
}
