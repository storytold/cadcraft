//! An OLE2FRAME is window-selectable (it counts in the extents, #2422): MOVE and COPY carry it by
//! the offset, and the transforms that would not keep it axis aligned are refused before anything
//! reports success (review on #2587).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, RawTag, Space, Unknown};
use serde_json::json;

fn session() -> (Session, String) {
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    let mut d = Drawing::new_imperial();
    let kind = EntityKind::Unknown(Unknown {
        dxf_type: "OLE2FRAME".into(),
        tags: vec![tag(10, "30"), tag(20, "-19"), tag(11, "35"), tag(21, "-22")],
        graphics: Vec::new(),
    });
    let h = d.add(&Space::Model, Common::default(), kind).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "ole.dxf", None);
    (s, h.hex())
}

fn corners(s: &Session) -> Vec<(i32, String)> {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .filter_map(|e| {
            if let EntityKind::Unknown(u) = &e.kind { Some(u.tags.iter().map(|t| (t.code, t.value.clone())).collect::<Vec<_>>()) } else { None }
        })
        .flatten()
        .collect()
}

#[test]
fn move_and_copy_carry_an_ole_frame() {
    let (mut s, h) = session();
    s.execute("move", &json!({ "handles": [h], "delta": [10, 5] })).unwrap();
    let want: Vec<(i32, String)> = [(10, "40"), (20, "-14"), (11, "45"), (21, "-17")].iter().map(|(c, v)| (*c, v.to_string())).collect();
    assert_eq!(corners(&s), want);
    s.execute("copy", &json!({ "handles": [h], "delta": [10, 5] })).unwrap();
    let all = corners(&s);
    assert_eq!(all.len(), 8);
    assert_eq!(all[4..].iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["50", "-9", "55", "-12"]);
}

#[test]
fn rotate_and_mirror_refuse_an_ole_frame() {
    let (mut s, h) = session();
    let before = corners(&s);
    for (cmd, p) in
        [("rotate", json!({ "handles": [h], "base": [0, 0], "angle": 30 })), ("mirror", json!({ "handles": [h], "p1": [0, 0], "p2": [1, 0] }))]
    {
        let e = s.execute(cmd, &p).expect_err(cmd);
        assert!(e.to_string().contains("OLE object"), "{cmd}: {e}");
    }
    assert_eq!(corners(&s), before);
    assert_eq!(s.doc().unwrap().model.len(), 1, "nothing was copied");
}

/// The OLE data's marker and four corners (x, y, z doubles each), as hex split into chunks.
fn data_session(chunks: &[usize], hex_override: Option<&str>) -> (Session, String) {
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    let mut blob = vec![1u8, 0];
    for (x, y) in [(30.0f64, -19.0f64), (35.0, -19.0), (35.0, -22.0), (30.0, -22.0)] {
        for v in [x, y, 7.0] {
            blob.extend_from_slice(&v.to_le_bytes());
        }
    }
    let hex: String = hex_override.map(str::to_string).unwrap_or_else(|| blob.iter().map(|b| format!("{b:02X}")).collect());
    let mut tags = vec![tag(10, "30"), tag(20, "-19"), tag(11, "35"), tag(21, "-22")];
    let mut at = 0;
    for &n in chunks {
        let end = (at + n).min(hex.len());
        tags.push(tag(310, &hex[at..end]));
        at = end;
    }
    if at < hex.len() {
        tags.push(tag(310, &hex[at..]));
    }
    let mut d = Drawing::new_imperial();
    let h =
        d.add(&Space::Model, Common::default(), EntityKind::Unknown(Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() })).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "ole.dxf", None);
    (s, h.hex())
}

fn data_tags(s: &Session) -> Vec<String> {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .filter_map(|e| {
            if let EntityKind::Unknown(u) = &e.kind {
                Some(u.tags.iter().filter(|t| t.code == 310).map(|t| t.value.clone()).collect::<Vec<_>>())
            } else {
                None
            }
        })
        .flatten()
        .collect()
}

#[test]
fn move_also_moves_the_corners_in_the_ole_data() {
    let (mut s, h) = data_session(&[10, 100, 40], None);
    let before = data_tags(&s);
    s.execute("move", &json!({ "handles": [h], "delta": [10, 5] })).unwrap();
    let after = data_tags(&s);
    assert_eq!(after.iter().map(String::len).collect::<Vec<_>>(), before.iter().map(String::len).collect::<Vec<_>>(), "chunk lengths are kept");
    let hex: String = after.concat();
    let bytes: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
    let f = |o: usize| f64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
    let want = [(40.0, -14.0), (45.0, -14.0), (45.0, -17.0), (40.0, -17.0)];
    for (c, (x, y)) in want.iter().enumerate() {
        assert_eq!((f(2 + c * 24), f(10 + c * 24), f(18 + c * 24)), (*x, *y, 7.0), "corner {c}");
    }
}

#[test]
fn move_leaves_malformed_or_short_ole_data_alone() {
    for (chunks, hex) in [(vec![4], "0100"), (vec![3, 3], "ABCDE"), (vec![10], "ZZ0100ZZ0100"), (vec![2], "é")] {
        let (mut s, h) = data_session(&chunks, Some(hex));
        let before = data_tags(&s);
        s.execute("move", &json!({ "handles": [h], "delta": [10, 5] })).unwrap();
        assert_eq!(data_tags(&s), before, "{hex}");
        assert_eq!(corners(&s)[0].1, "40", "the corner groups still move");
    }
}

/// OLE data whose bytes are not this frame's corners (an unknown header, so the layout does not
/// apply) is not rewritten by MOVE; the frame's own corner groups still move (review on #2587).
#[test]
fn move_leaves_ole_data_that_is_not_the_frames_corners_alone() {
    let mut blob = vec![9u8, 9];
    for (x, y) in [(1.0f64, 2.0f64), (3.0, 2.0), (3.0, 4.0), (1.0, 4.0)] {
        for v in [x, y, 7.0] {
            blob.extend_from_slice(&v.to_le_bytes());
        }
    }
    let hex: String = blob.iter().map(|b| format!("{b:02X}")).collect();
    let (mut s, h) = data_session(&[40, 100], Some(&hex));
    let before = data_tags(&s);
    s.execute("move", &json!({ "handles": [h], "delta": [10, 5] })).unwrap();
    assert_eq!(data_tags(&s), before);
    assert_eq!(corners(&s)[0].1, "40", "the corner groups still move");
}

#[test]
fn mocoro_refuses_before_it_changes_anything() {
    let (mut s, h) = session();
    let before = corners(&s);
    let undo = s.state().unwrap().undo.len();
    let ops = json!([{ "move": [10, 5] }, { "copy": [20, 0] }, { "rotate": 30 }]);
    let e = s.execute("mocoro", &json!({ "handles": [h], "base": [0, 0], "ops": ops })).expect_err("rotate");
    assert!(e.to_string().contains("OLE object"), "{e}");
    assert_eq!(corners(&s), before, "the earlier move and copy were not applied");
    assert_eq!(s.doc().unwrap().model.len(), 1);
    assert_eq!(s.state().unwrap().undo.len(), undo);
}

#[test]
fn a_locked_ole_frame_does_not_block_an_in_place_rotation() {
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    let mut d = Drawing::new_imperial();
    d.ensure_layer("L");
    let common = Common { layer: "L".into(), ..Common::default() };
    let kind = EntityKind::Unknown(Unknown {
        dxf_type: "OLE2FRAME".into(),
        tags: vec![tag(10, "30"), tag(20, "-19"), tag(11, "35"), tag(21, "-22")],
        graphics: Vec::new(),
    });
    let ole = d.add(&Space::Model, common, kind).unwrap();
    if let Some(l) = d.layer_mut("L") {
        l.locked = true;
    }
    let mut s = Session::empty();
    s.open_drawing(d, "ole.dxf", None);
    let ln = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let ln = ln["handle"].as_str().or_else(|| ln["handles"][0].as_str()).unwrap().to_string();
    let before = corners(&s);
    s.execute("rotate", &json!({ "handles": [ln.clone(), ole.hex()], "base": [0, 0], "angle": 90 })).unwrap();
    assert_eq!(corners(&s), before, "the locked frame is left alone");
    let d = s.doc().unwrap();
    let e = d.entity(cadcraft_engine::doc::Handle::parse_hex(&ln).unwrap()).unwrap();
    let cadcraft_engine::doc::EntityKind::Line(l) = &e.kind else { panic!("line") };
    assert!((l.b.y - 10.0).abs() < 1e-9 && l.b.x.abs() < 1e-9, "{l:?}");
}

/// The four corners (x, y) in the OLE data header, read back from the 310 groups.
fn data_corners(s: &Session) -> Vec<(f64, f64)> {
    let hex: String = data_tags(s).concat();
    let bytes: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
    let f = |o: usize| f64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
    (0..4).map(|c| (f(2 + c * 24), f(10 + c * 24))).collect()
}

fn line_in(s: &mut Session) -> String {
    let ln = s.execute("line", &json!({ "points": [[1, 2], [4, 6]] })).unwrap();
    ln["handle"].as_str().or_else(|| ln["handles"][0].as_str()).unwrap().to_string()
}

fn line_ends(s: &Session, h: &str) -> ((f64, f64), (f64, f64)) {
    let e = s.doc().unwrap().entity(cadcraft_engine::doc::Handle::parse_hex(h).unwrap()).unwrap();
    let EntityKind::Line(l) = &e.kind else { panic!("line") };
    ((l.a.x, l.a.y), (l.b.x, l.b.y))
}

/// SCALE with a uniform positive factor carries an OLE frame with the rest of the selection: the
/// corner groups and the corners in the OLE data are both mapped (review on #2587).
#[test]
fn scale_carries_an_ole_frame_with_the_rest_of_the_selection() {
    let (mut s, h) = data_session(&[10, 100, 40], None);
    let ln = line_in(&mut s);
    s.execute("scale", &json!({ "handles": [ln.clone(), h], "base": [0, 0], "factor": 2 })).unwrap();
    assert_eq!(line_ends(&s, &ln), ((2.0, 4.0), (8.0, 12.0)));
    let want: Vec<(i32, String)> = [(10, "60"), (20, "-38"), (11, "70"), (21, "-44")].iter().map(|(c, v)| (*c, v.to_string())).collect();
    let tags: Vec<(i32, String)> = corners(&s).into_iter().filter(|(c, _)| *c != 310).collect();
    assert_eq!(tags, want);
    assert_eq!(data_corners(&s), vec![(60.0, -38.0), (70.0, -38.0), (70.0, -44.0), (60.0, -44.0)]);
}

/// MOCORO with a scale step carries the frame too, like SCALE.
#[test]
fn mocoro_scales_an_ole_frame() {
    let (mut s, h) = data_session(&[10, 100, 40], None);
    s.execute("mocoro", &json!({ "handles": [h], "base": [0, 0], "ops": [{ "scale": 3 }] })).unwrap();
    assert_eq!(data_corners(&s)[0], (90.0, -57.0));
    assert_eq!(corners(&s)[0].1, "90");
}

/// ARRAYPATH with align rotates each copy, which an OLE frame refuses. The refusal comes before
/// the first copy is added: an error does not roll the drawing back (review on #2587).
#[test]
fn arraypath_refuses_before_adding_any_copy() {
    let (mut s, h) = session();
    // Straight for 30 units, then a right-angle bend: the first copies only move, a later one turns.
    let path = s.execute("pline", &json!({ "points": [[0, 0], [30, 0], [30, 30]] })).unwrap();
    let path = path["handle"].as_str().or_else(|| path["handles"][0].as_str()).unwrap().to_string();
    let count = s.doc().unwrap().model.len();
    let before = corners(&s);
    let e = s.execute("arraypath", &json!({ "handles": [h], "path": path, "count": 7, "align": true })).expect_err("align");
    assert!(e.to_string().contains("OLE object"), "{e}");
    assert_eq!(s.doc().unwrap().model.len(), count, "no copy was added");
    assert_eq!(corners(&s), before);
}

/// A refused command leaves the drawing and its undo history alone: UNDO afterwards takes back the
/// earlier MOVE, not a phantom step (review on #2587).
#[test]
fn a_refused_rotation_adds_no_undo_step() {
    let (mut s, h) = session();
    let original = corners(&s);
    s.execute("move", &json!({ "handles": [h.clone()], "delta": [10, 5] })).unwrap();
    let undo = s.state().unwrap().undo.len();
    s.execute("rotate", &json!({ "handles": [h], "base": [0, 0], "angle": 30 })).expect_err("rotate");
    assert_eq!(s.state().unwrap().undo.len(), undo);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(corners(&s), original);
}

/// The classic -ARRAY makes separate copies: a polar array that turns its items refuses an OLE
/// frame before the first copy, and one that keeps the items upright carries it.
#[test]
fn classic_polar_array_refuses_a_turned_frame_but_not_an_upright_one() {
    let (mut s, h) = session();
    let before = corners(&s);
    let turned = json!({ "handles": [h.clone()], "type": "polar", "center": [0, 0], "count": 4, "rotate": true });
    let e = s.execute("-array", &turned).expect_err("turned items");
    assert!(e.to_string().contains("OLE object"), "{e}");
    assert_eq!((s.doc().unwrap().model.len(), corners(&s)), (1, before));
    let upright = json!({ "handles": [h], "type": "polar", "center": [0, 0], "count": 4, "rotate": false });
    s.execute("-array", &upright).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 4);
}

/// The frame is picked by its outline but is not geometry for other commands: a line across it is
/// not cut at its edges by TRIM, and object snap near its corner offers no frame point (review on
/// #2587).
#[test]
fn ole_frame_is_not_a_trim_edge_or_snap_target() {
    use cadcraft_engine::snap::{mode, osnap};
    let (mut s, _frame) = session();
    let ln = s.execute("line", &json!({ "points": [[28, -20.5], [37, -20.5]] })).unwrap();
    let ln = ln["handle"].as_str().or_else(|| ln["handles"][0].as_str()).unwrap().to_string();
    // No cutting edge is named, so every object but the line itself is one.
    let _ = s.execute("trim", &json!({ "handle": ln.clone(), "pick": [32, -20.5] }));
    assert_eq!(line_ends(&s, &ln), ((28.0, -20.5), (37.0, -20.5)), "the line is not cut at the frame");
    assert_eq!(s.doc().unwrap().model.len(), 2);
    let all = mode::END | mode::MID | mode::INT | mode::PER | mode::CEN | mode::QUA | mode::NOD;
    let hit = osnap(s.doc().unwrap(), &Space::Model, cadcraft_engine::geom::Vec2::new(30.0, -19.0), 0.5, all, None, false);
    assert!(hit.is_none(), "no snap point on the frame: {hit:?}");
}

/// A chunk of proxy graphics: its size and type, then `data`.
fn graphics_chunk(kind: u32, data: &[u8]) -> Vec<u8> {
    [&(8 + data.len() as u32).to_le_bytes()[..], &kind.to_le_bytes()[..], data].concat()
}

fn doubles(v: &[f64]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A 2000 DXF with one OLE2FRAME from (10, 24) to (18, 20) that has no picture and is drawn by its
/// proxy graphics: a line from corner to corner, a circle and a text.
fn drawn_by_graphics() -> Vec<u8> {
    let hex =
        |b: &[u8]| -> String { b.chunks(127).map(|c| format!("310\n{}\n", c.iter().map(|b| format!("{b:02X}")).collect::<String>())).collect() };
    let line = [&2u32.to_le_bytes()[..], &doubles(&[10.0, 20.0, 0.0, 18.0, 24.0, 0.0])].concat();
    let text = [&doubles(&[11.0, 21.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.5, 1.0, 0.0])[..], b"A1\0\0"].concat();
    let chunks = [graphics_chunk(6, &line), graphics_chunk(2, &doubles(&[14.0, 22.0, 0.0, 1.0, 0.0, 0.0, 1.0])), graphics_chunk(10, &text)];
    let body = chunks.concat();
    let graphics = [&(8 + body.len() as u32).to_le_bytes()[..], &(chunks.len() as u32).to_le_bytes()[..], &body].concat();
    let mut data = vec![0x80u8, 0x55];
    data.extend(doubles(&[10.0, 24.0, 0.0, 18.0, 24.0, 0.0, 18.0, 20.0, 0.0, 10.0, 20.0, 0.0]));
    let mut extension = [0u8; 30];
    extension[16] = 1; // an embedded object
    data.extend(extension);
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nOLE2FRAME\n5\n2B\n100\nAcDbEntity\n8\n0\n\
         92\n{}\n{}100\nAcDbOle2Frame\n70\n2\n3\nOLE Object\n10\n10\n20\n24\n30\n0\n11\n18\n21\n20\n31\n0\n71\n2\n72\n0\n90\n{}\n{}1\nOLE\n\
         0\nENDSEC\n0\nEOF\n",
        graphics.len(),
        hex(&graphics),
        data.len(),
        hex(&data)
    )
    .into_bytes()
}

fn open_drawn_by_graphics() -> (Session, String) {
    let d = cadcraft_io::read_dxf(&drawn_by_graphics()).unwrap();
    let h = d.model.iter().next().unwrap().handle.hex();
    let mut s = Session::empty();
    s.open_drawing(d, "ole.dxf", None);
    (s, h)
}

/// What each OLE object shows, in numbers: the frame, the line, the circle and the text, and the
/// upper left and lower right corners its data holds.
fn shown(d: &Drawing) -> Vec<Vec<f64>> {
    let objects = d.model.iter().filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { Some(u) } else { None });
    objects
        .map(|u| {
            let f = cadcraft_engine::doc::ole_frame(&u.tags).expect("a frame");
            let mut out = vec![f[0].x, f[0].y, f[2].x, f[2].y];
            assert_eq!(u.graphics.len(), 3);
            for g in &u.graphics {
                match &g.kind {
                    EntityKind::Line(l) => out.extend([l.a.x, l.a.y, l.b.x, l.b.y]),
                    EntityKind::Circle(c) => out.extend([c.center.x, c.center.y, c.radius]),
                    EntityKind::Text(t) => out.extend([t.insert.x, t.insert.y, t.height, t.rotation]),
                    other => panic!("{other:?}"),
                }
            }
            let data = cadcraft_engine::doc::ole_data(&u.tags, usize::MAX);
            let f = |o: usize| f64::from_le_bytes(data[o..o + 8].try_into().unwrap());
            out.extend([f(2), f(10), f(50), f(58)]);
            out
        })
        .collect()
}

/// [`shown`] of the object once scaled by `k` about the origin and moved by `(x, y)`.
fn placed(k: f64, x: f64, y: f64) -> Vec<f64> {
    let p = |px: f64, py: f64| [px * k + x, py * k + y];
    let (frame, line) = ([p(10.0, 24.0), p(18.0, 20.0)].concat(), [p(10.0, 20.0), p(18.0, 24.0)].concat());
    let circle = [&p(14.0, 22.0)[..], &[k]].concat();
    let text = [&p(11.0, 21.0)[..], &[0.5 * k, 0.0]].concat();
    [frame.clone(), line, circle, text, frame].concat()
}

fn assert_shown(d: &Drawing, want: &[Vec<f64>], when: &str) {
    let got = shown(d);
    assert_eq!(got.len(), want.len(), "{when}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.len() == w.len() && g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-9), "{when}: {g:?}, not {w:?}");
    }
}

/// An OLE object drawn by its proxy graphics takes them along through MOVE, SCALE and COPY, on
/// screen and in the file: they are read from the record's bytes when it is opened again (#5282).
#[test]
fn proxy_graphics_follow_their_ole_frame() {
    let saved_and_opened = |s: &Session, want: &[Vec<f64>], when: &str| {
        let d = s.doc().unwrap();
        assert_shown(d, want, when);
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
        assert_shown(&back, want, &format!("{when}, saved and opened"));
    };
    let (mut s, h) = open_drawn_by_graphics();
    saved_and_opened(&s, &[placed(1.0, 0.0, 0.0)], "as read");
    s.execute("move", &json!({ "handles": [h], "delta": [100, 0] })).unwrap();
    saved_and_opened(&s, &[placed(1.0, 100.0, 0.0)], "moved");
    s.execute("scale", &json!({ "handles": [h], "base": [0, 0], "factor": 2 })).unwrap();
    saved_and_opened(&s, &[placed(2.0, 200.0, 0.0)], "moved and scaled");
    s.execute("copy", &json!({ "handles": [h], "delta": [0, 50] })).unwrap();
    saved_and_opened(&s, &[placed(2.0, 200.0, 0.0), placed(2.0, 200.0, 50.0)], "copied");
    s.execute("undo", &json!({})).unwrap();
    s.execute("undo", &json!({})).unwrap();
    s.execute("undo", &json!({})).unwrap();
    assert_shown(s.doc().unwrap(), &[placed(1.0, 0.0, 0.0)], "undone");
}

/// Moving again changes the matrix the first move put around the graphics: the record doesn't grow.
#[test]
fn moving_proxy_graphics_again_keeps_their_size() {
    let (mut s, h) = open_drawn_by_graphics();
    let mut size = || {
        s.execute("move", &json!({ "handles": [h], "delta": [1, 2] })).unwrap();
        let d = s.doc().unwrap();
        d.model.iter().map(|e| if let EntityKind::Unknown(u) = &e.kind { u.proxy_graphics_bytes().len() } else { 0 }).sum::<usize>()
    };
    let once = size();
    assert_eq!((size(), size()), (once, once));
    assert_shown(s.doc().unwrap(), &[placed(1.0, 3.0, 6.0)], "moved three times");
}

/// A 2000 DXF with one OLE2FRAME from (0, 2) to (4, 0), drawn by the proxy graphics `chunks`.
fn drawn_by_chunks(chunks: &[Vec<u8>]) -> Vec<u8> {
    let hex =
        |b: &[u8]| -> String { b.chunks(127).map(|c| format!("310\n{}\n", c.iter().map(|b| format!("{b:02X}")).collect::<String>())).collect() };
    let body = chunks.concat();
    let graphics = [&(8 + body.len() as u32).to_le_bytes()[..], &(chunks.len() as u32).to_le_bytes()[..], &body].concat();
    let mut data = vec![0x80u8, 0x55];
    data.extend(doubles(&[0.0, 2.0, 0.0, 4.0, 2.0, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0]));
    let mut extension = [0u8; 30];
    extension[16] = 1; // an embedded object
    data.extend(extension);
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nOLE2FRAME\n5\n2B\n100\nAcDbEntity\n8\n0\n\
         92\n{}\n{}100\nAcDbOle2Frame\n70\n2\n3\nOLE Object\n10\n0\n20\n2\n30\n0\n11\n4\n21\n0\n31\n0\n71\n2\n72\n0\n90\n{}\n{}1\nOLE\n\
         0\nENDSEC\n0\nEOF\n",
        graphics.len(),
        hex(&graphics),
        data.len(),
        hex(&data)
    )
    .into_bytes()
}

/// The frame's corners and the ends of the first line of the only OLE object of `d`.
fn frame_and_line(d: &Drawing) -> (Vec<(f64, f64)>, ((f64, f64), (f64, f64))) {
    let Some(EntityKind::Unknown(u)) = d.model.iter().next().map(|e| &e.kind) else { panic!("no object") };
    let frame = cadcraft_engine::doc::ole_frame(&u.tags).unwrap().iter().map(|p| (p.x, p.y)).collect();
    let Some(EntityKind::Line(l)) = u.graphics.first().map(|g| &g.kind) else { panic!("no line in {:?}", u.graphics) };
    (frame, ((l.a.x, l.a.y), (l.b.x, l.b.y)))
}

/// A matrix chunk that translates by `x` along X, and a line from `(-big, 0)` to `(-big + 4, 0)`.
fn matrix_and_line(x: f64, big: f64) -> (Vec<u8>, Vec<u8>) {
    let matrix = graphics_chunk(29, &doubles(&[1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]));
    let line = graphics_chunk(6, &[&2u32.to_le_bytes()[..], &doubles(&[-big, 0.0, 0.0, -big + 4.0, 0.0, 0.0])].concat());
    (matrix, line)
}

/// Graphics under a matrix that translates by 2^53, with a line whose coordinates cancel it (it draws from 0 to 4),
/// keep a move of 1 in the file as on screen: the matrix alone would round the move away, leaving the line behind its
/// frame, so the move goes around it.
#[test]
fn a_small_move_keeps_a_line_under_a_large_translation_with_its_frame() {
    let big = 2f64.powi(53);
    let (matrix, line) = matrix_and_line(big, big);
    let d = cadcraft_io::read_dxf(&drawn_by_chunks(&[matrix, line, graphics_chunk(31, &[])])).unwrap();
    let h = d.model.iter().next().unwrap().handle.hex();
    let mut s = Session::empty();
    s.open_drawing(d, "ole.dxf", None);
    let (frame, line) = frame_and_line(s.doc().unwrap());
    assert_eq!((frame[0], line), ((0.0, 2.0), ((0.0, 0.0), (4.0, 0.0))), "as read");
    for x in [1.0, 2.0] {
        s.execute("move", &json!({ "handles": [h], "delta": [1, 0] })).unwrap();
        let d = s.doc().unwrap();
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
        for (d, when) in [(d, "moved"), (&back, "moved, saved and opened")] {
            let (frame, line) = frame_and_line(d);
            assert_eq!((frame[0], line), ((x, 2.0), ((x, 0.0), (x + 4.0, 0.0))), "{when} to {x}");
        }
    }
}

/// An OLE object whose graphics' own matrices leave no room for a move around the one that can't take it.
fn kept_by_its_graphics() -> (Session, String) {
    let big = 2f64.powi(53);
    let ((matrix, line), (identity, pop)) = (matrix_and_line(big, big), (matrix_and_line(0.0, 0.0).0, graphics_chunk(31, &[])));
    // The decoder holds 64 matrices at most.
    let chunks = [vec![matrix], vec![identity; 63], vec![line], vec![pop; 64]].concat();
    let d = cadcraft_io::read_dxf(&drawn_by_chunks(&chunks)).unwrap();
    let h = d.model.iter().next().unwrap().handle.hex();
    let mut s = Session::empty();
    s.open_drawing(d, "ole.dxf", None);
    (s, h)
}

/// The object stays as it was, its frame too, as an edit that would leave the range of numbers leaves it.
#[test]
fn a_move_that_cannot_be_kept_in_the_graphics_leaves_the_frame_where_it_was() {
    let (mut s, h) = kept_by_its_graphics();
    let before = frame_and_line(s.doc().unwrap());
    assert_eq!(before.1, ((0.0, 0.0), (4.0, 0.0)));
    s.execute("move", &json!({ "handles": [h], "delta": [1, 0] })).unwrap();
    assert_eq!(frame_and_line(s.doc().unwrap()), before);
}

/// The xdata of an object that stays where it was stays with it, in place, in a copy and pasted elsewhere.
#[test]
fn the_xdata_of_a_frame_kept_by_its_graphics_stays_with_it() {
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    let xdata = vec![tag(1001, "DEMOAPP"), tag(1011, "0"), tag(1021, "2"), tag(1031, "0")];
    for command in ["move", "copy", "pasteclip"] {
        let (mut s, h) = kept_by_its_graphics();
        let only = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.doc_mut().unwrap().modify_entity(only, |e| e.common.xdata.clone_from(&xdata)).unwrap();
        let (frame, _) = frame_and_line(s.doc().unwrap());
        if command == "pasteclip" {
            s.execute("copybase", &json!({ "base": [0, 0], "handles": [h] })).unwrap();
            s.execute(command, &json!({ "at": [1, 0] })).unwrap();
        } else {
            s.execute(command, &json!({ "handles": [h], "delta": [1, 0] })).unwrap();
        }
        let d = s.doc().unwrap();
        assert_eq!(d.model.iter().count(), if command == "move" { 1 } else { 2 }, "{command}");
        for e in d.model.iter() {
            let EntityKind::Unknown(u) = &e.kind else { panic!("{command}: no OLE object") };
            let corner = cadcraft_engine::doc::ole_frame(&u.tags).unwrap()[0];
            assert_eq!((corner.x, corner.y), frame[0], "{command}");
            assert_eq!(e.common.xdata, xdata, "{command}");
        }
    }
}

/// EXPLODE of a block turned or stretched keeps an OLE frame upright and fits it; its graphics
/// stay in the frame, the line from corner to corner, and the text is stretched as the frame is:
/// taller as the frame is taller, wider as it is wider, and not slanted.
#[test]
fn proxy_graphics_stay_in_a_frame_that_is_turned_or_stretched() {
    use cadcraft_engine::geom::{Mat3, Vec2};
    let parts = |d: &Drawing| {
        let Some(EntityKind::Unknown(u)) = d.model.iter().next().map(|e| &e.kind) else { panic!("no object") };
        let f = cadcraft_engine::doc::ole_frame(&u.tags).unwrap();
        let text = u.graphics.iter().find_map(|g| if let EntityKind::Text(t) = &g.kind { Some(t.clone()) } else { None }).expect("a text");
        let span = |c: fn(&Vec2) -> f64| f.iter().map(c).fold(f64::MIN, f64::max) - f.iter().map(c).fold(f64::MAX, f64::min);
        (u.graphics[0].kind.clone(), f, (span(|p| p.x), span(|p| p.y)), text)
    };
    let (_, _, (w0, h0), t0) = parts(&cadcraft_io::read_dxf(&drawn_by_graphics()).unwrap());
    for m in [Mat3::rotate(std::f64::consts::FRAC_PI_2), Mat3::rotate(0.7), Mat3::scale(2.0, 3.0), Mat3::mirror(Vec2::ZERO, Vec2::Y)] {
        let mut d = cadcraft_io::read_dxf(&drawn_by_graphics()).unwrap();
        for h in d.model.handles() {
            d.model.modify(h, |e| e.kind.transform(&m));
        }
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
        for d in [&d, &back] {
            let (first, f, (w, h), t) = parts(d);
            let EntityKind::Line(l) = &first else { panic!("{first:?}") };
            assert!(l.a.xy().near(f[3], 1e-9) && l.b.xy().near(f[1], 1e-9), "{m:?}: {l:?} in {f:?}");
            let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
            assert!(near(t.height / t0.height, h / h0), "{m:?}: the text's height {t:?}");
            assert!(near(t.height * t.width_factor / (t0.height * t0.width_factor), w / w0), "{m:?}: the text's width {t:?}");
            assert!(near(t.oblique, t0.oblique) && near(t.rotation, t0.rotation), "{m:?}: the text's slant and turn {t:?}");
        }
    }
}
