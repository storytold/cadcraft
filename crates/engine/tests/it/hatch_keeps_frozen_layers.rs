//! A hatch made in a viewport that hides a part of a block keeps being traced without that part,
//! wherever its block is edited from (#4636).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::{Entity, EntityKind, Handle, Hatch, RawTag, Unknown, set_xdata_app};
use cadcraft_engine::geom::Bounds2;
use serde_json::{Value, json};

/// A block with a 20 x 20 square on layer 0 and a 10 x 10 one inside it on "Hidden", which the
/// active viewport freezes; and the hatch made there, which fills the outer square.
struct Drawn {
    s: Session,
    freezes: Value,
    shows: Value,
    block: Handle,
    hatch: Handle,
}

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn drawn() -> Drawn {
    draw_part(false)
}

fn draw_part(with_spare: bool) -> Drawn {
    draw_squares(with_spare, false)
}

fn draw_squares(with_spare: bool, surrounding: bool) -> Drawn {
    let mut s = Session::new();
    let mut square = |a: f64, b: f64| s.execute("rectang", &json!({ "p1": [a, a], "p2": [b, b] })).unwrap()["handle"].clone();
    let (outer, inner) = (square(0.0, 20.0), square(5.0, 15.0));
    let surround = surrounding.then(|| square(-10.0, 30.0));
    s.execute("layer.new", &json!({ "name": "Hidden" })).unwrap();
    s.execute("properties.set", &json!({ "handles": [inner], "layer": "Hidden" })).unwrap();
    let mut parts = vec![outer, inner];
    parts.extend(surround);
    let mut frozen = vec!["Hidden"];
    if with_spare {
        for name in ["Walls", "Spare"] {
            s.execute("layer.new", &json!({ "name": name })).unwrap();
        }
        s.execute("properties.set", &json!({ "handles": [parts[0]], "layer": "Walls" })).unwrap();
        let line = s.execute("line", &json!({ "points": [[30, 0], [30, 10]] })).unwrap()["handles"][0].clone();
        s.execute("properties.set", &json!({ "handles": [line], "layer": "Spare" })).unwrap();
        parts.push(line);
        frozen.push("Spare");
    }
    s.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": parts })).unwrap();
    let block = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let (freezes, shows) = (r["viewports"][0].clone(), r["viewports"][1].clone());
    s.execute("vplayer", &json!({ "handles": [freezes], "freeze": frozen })).unwrap();
    s.execute("mspace", &json!({ "handle": freezes })).unwrap();
    let hatch = handle(&s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap()["handle"]);
    let d = Drawn { s, freezes, shows, block, hatch };
    assert_eq!(d.fill(), (0.0, 20.0));
    d
}

impl Drawn {
    fn enter(&mut self, viewport: &Value) {
        self.s.execute("mspace", &json!({ "handle": viewport })).unwrap();
    }

    fn run(&mut self, id: &str, p: Value) {
        self.s.execute(id, &p).unwrap();
    }

    fn hatches(&self) -> Vec<(Handle, Hatch)> {
        let hatch = |k: &EntityKind| if let EntityKind::Hatch(h) = k { Some(h.clone()) } else { None };
        self.s.doc().unwrap().model.iter().filter_map(|e| Some((e.handle, hatch(&e.kind)?))).collect()
    }

    /// The left edge and the width of what the hatch fills; it is still associative.
    fn fill(&self) -> (f64, f64) {
        self.fill_of(self.hatch)
    }

    fn fill_of(&self, h: Handle) -> (f64, f64) {
        let (_, h) = self.hatches().into_iter().find(|(x, _)| *x == h).unwrap();
        assert!(h.associative && h.loops.iter().all(|l| !l.sources.is_empty()), "linked to the block");
        let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
        (b.min.x.round(), b.width().round())
    }

    fn move_block(&mut self, by: f64) {
        let block = self.block.hex();
        self.run("move", json!({ "handles": [block], "from": [0, 0], "to": [by, 0] }));
    }
}

#[test]
fn moving_the_block_and_undoing_it_keep_the_fill() {
    let mut d = drawn();
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0));
    d.run("undo", json!({}));
    assert_eq!(d.fill(), (0.0, 20.0));
    // From a viewport that draws the whole block, too.
    let shows = d.shows.clone();
    d.enter(&shows);
    d.move_block(50.0);
    assert_eq!(d.fill(), (50.0, 20.0));
    d.run("undo", json!({}));
    assert_eq!(d.fill(), (0.0, 20.0));
}

#[test]
fn scaled_and_plain_copies_keep_the_fill_from_any_viewport() {
    for (x, y) in [(2, 3), (2, 2)] {
        for whole in [false, true] {
            let mut d = drawn();
            let v = if whole { d.shows.clone() } else { d.freezes.clone() };
            d.enter(&v);
            let both = json!([d.block.hex(), d.hatch.hex()]);
            d.run("scale", json!({ "handles": both, "base": [-100, 0], "x": x, "y": y, "copy": true }));
            let copy = d.hatches().iter().map(|(h, _)| *h).find(|h| *h != d.hatch).unwrap();
            assert_eq!(d.fill_of(copy), (100.0, 40.0), "{x} by {y}, whole block shown: {whole}");
            assert_eq!(d.fill(), (0.0, 20.0));
        }
    }
}

#[test]
fn the_fill_follows_a_rename_of_the_frozen_layer_and_a_reload() {
    let mut d = drawn();
    d.run("layer.set", json!({ "name": "Hidden", "newName": "Inside" }));
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0), "the layer was renamed");
    cadcraft_io::dwg_worker::allow_in_process();
    let saved = d.s.doc().unwrap().clone();
    // DWG is not in every build.
    let dwg = !cfg!(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")));
    for name in ["a.dxf", "a.dwg"].into_iter().take(if dwg { 2 } else { 1 }) {
        let bytes = cadcraft_io::write(&saved, name).unwrap();
        d.s.open_drawing(cadcraft_io::read(&bytes, name).unwrap(), name, None);
        d.run("layout.set", json!({ "name": "Model" }));
        d.move_block(-60.0);
        assert_eq!(d.fill(), (40.0, 20.0), "{name}: read back, and moved on the Model tab");
    }
}

/// LAYMRG moves the hidden part to another layer: the hatch is still traced without it, also after
/// an undo and after a reload.
#[test]
fn the_fill_stays_when_the_frozen_layer_is_merged_into_another() {
    let mut d = drawn();
    d.run("layer.new", json!({ "name": "Inside" }));
    d.run("laymrg", json!({ "from": "Hidden", "to": "Inside" }));
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0));
    d.run("undo", json!({}));
    d.run("undo", json!({}));
    assert!(d.s.doc().unwrap().layer("Hidden").is_some());
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0), "the merge was undone");
    d.run("laymrg", json!({ "from": "Hidden", "to": "Inside" }));
    cadcraft_io::dwg_worker::allow_in_process();
    let saved = d.s.doc().unwrap().clone();
    // DWG is not in every build.
    let dwg = !cfg!(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")));
    for name in ["a.dxf", "a.dwg"].into_iter().take(if dwg { 2 } else { 1 }) {
        let bytes = cadcraft_io::write(&saved, name).unwrap();
        d.s.open_drawing(cadcraft_io::read(&bytes, name).unwrap(), name, None);
        d.run("layout.set", json!({ "name": "Model" }));
        d.move_block(-60.0);
        assert_eq!(d.fill(), (40.0, 20.0), "{name}");
    }
}

/// The hidden part is also drawn by a proxy object's graphics. They move to the target layer with the
/// other parts, so the hatch is still traced without them and keeps its link.
#[test]
fn proxy_graphics_on_the_merged_layer_stay_left_out() {
    let mut d = drawn();
    d.run("layer.new", json!({ "name": "Inside" }));
    let doc = d.s.doc_mut().unwrap();
    let handle = doc.new_handle();
    let part = std::sync::Arc::make_mut(doc.blocks.get_mut("PART").unwrap());
    let inner = part.entities.iter().find(|e| e.common.layer == "Hidden").unwrap().as_ref().clone();
    let proxy = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![inner] };
    part.entities.push(Entity::new(handle, EntityKind::Unknown(proxy)));
    d.run("laymrg", json!({ "from": "Hidden", "to": "Inside" }));
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0), "{:?}", d.s.log);
}

/// The hatch is bounded by parts on one of the two layers and made without those on the other. Once
/// merged, no layers left out give it any more: it keeps its shape and lets go of its objects,
/// whichever of the two layers is merged away.
#[test]
fn merging_the_frozen_layer_with_one_the_hatch_uses_unlinks_it_as_it_is() {
    for (from, to) in [("Hidden", "Walls"), ("Walls", "Hidden")] {
        let mut d = drawn();
        d.run("layer.new", json!({ "name": "Walls" }));
        let outer = d.s.doc().unwrap().block("PART").unwrap().entities.iter().find(|e| e.common.layer == "0").unwrap().handle;
        let part = std::sync::Arc::make_mut(d.s.doc_mut().unwrap().blocks.get_mut("PART").unwrap());
        part.entities.modify(outer, |e| e.common.layer = "Walls".into());
        let result = d.s.execute("laymrg", &json!({ "from": from, "to": to })).unwrap();
        let notes = result["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].as_str().unwrap().contains("no longer associative"), "{result}");
        assert!(d.s.log.iter().any(|l| l.contains("no longer associative")), "{from} into {to}: {:?}", d.s.log);
        d.move_block(100.0);
        let h = only_hatch(&d.s);
        let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
        assert_eq!((h.associative, b.min.x.round(), b.width().round()), (false, 0.0, 20.0), "{from} into {to}");
    }
}

#[test]
fn merging_spare_into_walls_keeps_the_outer_fill_linked() {
    let mut d = draw_part(true);
    d.run("laymrg", json!({ "from": "Spare", "to": "Walls" }));
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0));
}

#[test]
fn a_merge_keeps_the_shorter_trace_when_the_remapped_record_overflows() {
    let mut d = draw_part(true);
    let target = "LongWalls".repeat(10);
    d.run("layer.set", json!({ "name": "Walls", "newName": target }));
    let app = "OTHER_DATA";
    d.s.doc_mut().unwrap().model.modify(d.hatch, |e| {
        // Fill the remaining xdata budget with another app's data. Replacing "Spare" with the
        // longer target name would exceed that budget, but just excluding "Hidden" will fit.
        let used: usize = e.common.xdata.iter().map(|t| t.value.len() + 4).sum();
        let count = 64;
        let string_bytes = 16 * 1024 - used - app.len() - 4 - 4 * count;
        let groups: Vec<_> =
            (0..count).map(|i| RawTag { code: 1000, value: "x".repeat(string_bytes / count + usize::from(i < string_bytes % count)) }).collect();
        set_xdata_app(&mut e.common.xdata, app, Some(&groups));
    });
    let result = d.s.execute("laymrg", &json!({ "from": "Spare", "to": target })).unwrap();
    assert!(result.get("notes").is_none(), "{result}");
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0));
}

fn merge_in_block_editor(surrounding: bool) {
    let mut d = draw_squares(true, surrounding);
    d.run("layout.set", json!({ "name": "Model" }));
    d.run("bedit", json!({ "name": "PART" }));
    d.run("laymrg", json!({ "from": "Spare", "to": "Walls" }));
    d.run("bclose", json!({ "save": true }));
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0));
    d.run("undo", json!({}));
    assert_eq!(d.fill(), (0.0, 20.0));
    d.run("undo", json!({}));
    assert!(d.s.doc().unwrap().layer("Spare").is_some());
    d.move_block(50.0);
    assert_eq!(d.fill(), (50.0, 20.0));
}

#[test]
fn merge_in_block_editor_keeps_the_model_hatch_linked() {
    merge_in_block_editor(false);
}

#[test]
fn merge_in_block_editor_does_not_expand_the_fill_to_a_surrounding_square() {
    merge_in_block_editor(true);
}

#[test]
fn merge_rechecks_a_hatch_of_a_nested_reference_in_a_definition() {
    let mut d = draw_part(true);
    d.run("layout.set", json!({ "name": "Model" }));
    d.run("block", json!({ "name": "PAIR", "base": [0, 0], "handles": [d.block.hex(), d.hatch.hex()] }));
    d.run("laymrg", json!({ "from": "Spare", "to": "Walls" }));
    d.run("bedit", json!({ "name": "PAIR" }));
    d.hatch = d.hatches()[0].0;
    d.block = d.s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0));
}

#[test]
fn merging_spare_into_walls_while_hidden_is_frozen_keeps_it_excluded_after_thaw() {
    let mut d = draw_part(true);
    d.run("layer.set", json!({ "name": "Hidden", "frozen": true }));
    d.run("laymrg", json!({ "from": "Spare", "to": "Walls" }));
    d.run("layer.set", json!({ "name": "Hidden", "frozen": false }));
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0));
}

/// The layer that bounds the hatch is frozen, or off, in the whole drawing while other layers are
/// merged into the one the hatch is traced without. The hatch can't be traced just then, but no
/// part it uses moved: it is still linked once the layer shows again.
#[test]
fn a_merge_while_the_boundary_layer_is_hidden_keeps_the_link() {
    for (hide, show) in [(json!({ "frozen": true }), json!({ "frozen": false })), (json!({ "on": false }), json!({ "on": true }))] {
        let mut d = drawn();
        let set = |d: &mut Drawn, mut p: Value| {
            p["name"] = json!("Walls");
            d.run("layer.set", p);
        };
        for name in ["Walls", "Spare"] {
            d.run("layer.new", json!({ "name": name }));
        }
        let outer = d.s.doc().unwrap().block("PART").unwrap().entities.iter().find(|e| e.common.layer == "0").unwrap().handle;
        let part = std::sync::Arc::make_mut(d.s.doc_mut().unwrap().blocks.get_mut("PART").unwrap());
        part.entities.modify(outer, |e| e.common.layer = "Walls".into());
        set(&mut d, hide.clone());
        d.run("laymrg", json!({ "from": "Spare", "to": "Hidden" }));
        set(&mut d, show);
        d.move_block(100.0);
        assert_eq!(d.fill(), (100.0, 20.0), "{hide}: {:?}", d.s.log);
    }
}

/// A square from `a` to `b` on `layer`, which is made when it isn't there.
fn square_on(s: &mut Session, a: f64, b: f64, layer: &str) -> Value {
    let _ = s.execute("layer.new", &json!({ "name": layer }));
    let h = s.execute("rectang", &json!({ "p1": [a, a], "p2": [b, b] })).unwrap()["handle"].clone();
    s.execute("properties.set", &json!({ "handles": [h], "layer": layer })).unwrap();
    h
}

/// The block PART of `parts`, and the hatch made in a viewport that freezes `frozen`, which fills
/// the outer 20 x 20 square.
fn hatch_in_view(mut s: Session, parts: Vec<Value>, frozen: &[&str]) -> Drawn {
    s.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": parts })).unwrap();
    let block = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let (freezes, shows) = (r["viewports"][0].clone(), r["viewports"][1].clone());
    s.execute("vplayer", &json!({ "handles": [freezes], "freeze": frozen })).unwrap();
    s.execute("mspace", &json!({ "handle": freezes })).unwrap();
    let hatch = handle(&s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap()["handle"]);
    let d = Drawn { s, freezes, shows, block, hatch };
    assert_eq!(d.fill(), (0.0, 20.0));
    d
}

/// The hatch is traced without "Hidden", whose square is in a reference on "Gate", frozen for now.
/// Merging the outer square's layer into "Hidden" leaves no record that gives the fill once "Gate"
/// shows again: only a layer that hides the inner square keeps the empty record tracing the outer
/// one. The hatch keeps its shape and is no longer associative, with a message.
#[test]
fn a_record_that_only_fits_while_a_nested_reference_is_frozen_unlinks_the_hatch() {
    let mut s = Session::new();
    let outer = square_on(&mut s, 0.0, 20.0, "Walls");
    let inner = square_on(&mut s, 5.0, 15.0, "Hidden");
    s.execute("layer.new", &json!({ "name": "Gate" })).unwrap();
    s.execute("block", &json!({ "name": "NEST", "base": [0, 0], "handles": [inner] })).unwrap();
    let nest = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle.hex();
    s.execute("properties.set", &json!({ "handles": [nest], "layer": "Gate" })).unwrap();
    let mut d = hatch_in_view(s, vec![outer, json!(nest)], &["Hidden"]);
    d.run("layer.set", json!({ "name": "Gate", "frozen": true }));
    let result = d.s.execute("laymrg", &json!({ "from": "Walls", "to": "Hidden" })).unwrap();
    assert!(result["notes"][0].as_str().is_some_and(|n| n.contains("no longer associative")), "{result}");
    d.run("layer.set", json!({ "name": "Gate", "frozen": false }));
    d.move_block(100.0);
    let h = only_hatch(&d.s);
    let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
    assert_eq!((h.associative, b.min.x.round(), b.width().round()), (false, 0.0, 20.0));
}

/// An inner square on "Extra" is frozen in the whole drawing from the start, and the boundary's layer
/// is frozen for a moment. Merging an empty layer into "Hidden" moves no part of the boundary: the
/// link stays, and the fill is the same once the boundary's layer shows again.
#[test]
fn a_merge_that_moves_no_boundary_part_keeps_the_link_with_another_layer_frozen() {
    let mut s = Session::new();
    let outer = square_on(&mut s, 0.0, 20.0, "Walls");
    let inner = square_on(&mut s, 5.0, 15.0, "Hidden");
    let extra = square_on(&mut s, 7.0, 13.0, "Extra");
    s.execute("layer.new", &json!({ "name": "Spare" })).unwrap();
    s.execute("layer.set", &json!({ "name": "Extra", "frozen": true })).unwrap();
    let mut d = hatch_in_view(s, vec![outer, inner, extra], &["Hidden"]);
    d.run("layer.set", json!({ "name": "Walls", "frozen": true }));
    let result = d.s.execute("laymrg", &json!({ "from": "Spare", "to": "Hidden" })).unwrap();
    assert!(result.get("notes").is_none(), "{result}");
    d.run("layer.set", json!({ "name": "Walls", "frozen": false }));
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0), "{:?}", d.s.log);
}

/// The Block Editor keeps the block in model space and, as last saved, in its definition: both
/// hold the hatch. A hatch that loses its link is reported once.
#[test]
fn merge_in_block_editor_reports_a_lost_link_once() {
    let mut d = draw_part(true);
    d.run("layout.set", json!({ "name": "Model" }));
    d.run("block", json!({ "name": "PAIR", "base": [0, 0], "handles": [d.block.hex(), d.hatch.hex()] }));
    d.run("bedit", json!({ "name": "PAIR" }));
    let result = d.s.execute("laymrg", &json!({ "from": "Hidden", "to": "Walls" })).unwrap();
    assert_eq!(result["notes"].as_array().map(Vec::len), Some(1), "{result}");
    assert_eq!(d.s.log.iter().filter(|l| l.contains("no longer associative")).count(), 1, "{:?}", d.s.log);
}

/// A hatch made where the whole block is drawn still follows the whole block.
#[test]
fn a_hatch_of_the_whole_block_follows_the_whole_block() {
    let mut d = drawn();
    let shows = d.shows.clone();
    d.enter(&shows);
    let whole = handle(&d.s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap()["handle"]);
    let freezes = d.freezes.clone();
    d.enter(&freezes);
    d.move_block(100.0);
    assert_eq!((d.fill_of(whole), d.fill()), ((105.0, 10.0), (100.0, 20.0)));
}

/// HATCHEDIT in the viewport that hides a part adds an area only that view gives, to a hatch made
/// from the whole block. No one way of tracing gives both areas, so the hatch lets go of its
/// objects rather than change its first area at the next move.
#[test]
fn an_area_added_in_another_view_does_not_change_the_first_one_later() {
    let mut d = drawn();
    let second = handle(&d.s.execute("insert", &json!({ "name": "PART", "at": [200, 0] })).unwrap()["handle"]);
    let (shows, freezes) = (d.shows.clone(), d.freezes.clone());
    d.enter(&shows);
    let whole = d.s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap()["handle"].clone();
    d.enter(&freezes);
    d.run("hatchedit", json!({ "handles": [whole], "addPoints": [[210, 10]] }));
    let loops = |d: &Drawn| {
        let (_, h) = d.hatches().into_iter().find(|(h, _)| *h == handle(&whole)).unwrap();
        let mut b: Vec<Bounds2> = h.loops.iter().map(|l| Bounds2::from_points(l.vertices.iter().map(|v| v.p))).collect();
        b.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        b.iter().map(|b| (b.min.x.round(), b.width().round())).collect::<Vec<_>>()
    };
    assert_eq!(loops(&d), [(5.0, 10.0), (200.0, 20.0)]);
    assert!(d.s.log.iter().any(|l| l.contains("no longer associative")), "{:?}", d.s.log);
    d.run("move", json!({ "handles": [second.hex()], "from": [0, 0], "to": [0, 50] }));
    assert_eq!(loops(&d), [(5.0, 10.0), (200.0, 20.0)]);
}

/// A session in a viewport of Layout1 that freezes `first`, with another that freezes `second`, and
/// the references of blocks holding `squares`: lower left corner, size and the layer of each side.
fn blocks_seen(squares: &[(f64, f64, [&str; 4])], names: &[&str], first: &[String], second: &[String]) -> (Session, Vec<Handle>, Value) {
    let mut s = Session::new();
    for l in first.iter().chain(second) {
        s.execute("layer.new", &json!({ "name": l })).unwrap();
    }
    for name in names {
        let mut parts = Vec::new();
        for (at, size, layers) in squares.iter().filter(|(at, ..)| (*at >= 100.0) == (*name == "FAR")) {
            let (a, b) = (*at, at + size);
            for ((p, q), layer) in
                [([a, 0.0], [b, 0.0]), ([b, 0.0], [b, *size]), ([b, *size], [a, *size]), ([a, *size], [a, 0.0])].into_iter().zip(layers)
            {
                let h = s.execute("line", &json!({ "points": [p, q] })).unwrap()["handles"][0].clone();
                s.execute("properties.set", &json!({ "handles": [h], "layer": layer })).unwrap();
                parts.push(h);
            }
        }
        s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": parts })).unwrap();
    }
    let refs = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let (one, two) = (r["viewports"][0].clone(), r["viewports"][1].clone());
    s.execute("vplayer", &json!({ "handles": [one], "freeze": first })).unwrap();
    s.execute("vplayer", &json!({ "handles": [two], "freeze": second })).unwrap();
    s.execute("mspace", &json!({ "handle": one })).unwrap();
    (s, refs, two)
}

fn only_hatch(s: &Session) -> Hatch {
    s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None }).unwrap()
}

/// The hatch was made without layer A. HATCHEDIT, where B is hidden instead, adds an area that A
/// draws. The whole blocks give the new area but not the old one; the active view gives both.
#[test]
fn an_edit_keeps_the_link_when_the_active_view_gives_every_area() {
    // The inner square is open with either layer hidden, so the outer one is filled.
    let squares = [(0.0, 20.0, ["0"; 4]), (0.0, 10.0, ["A", "A", "B", "B"]), (200.0, 10.0, ["A"; 4])];
    let (mut s, refs, two) = blocks_seen(&squares, &["NEAR", "FAR"], &["A".into()], &["B".into()]);
    let hatch = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "ANSI31" })).unwrap()["handle"].clone();
    s.execute("mspace", &json!({ "handle": two })).unwrap();
    s.execute("hatchedit", &json!({ "handles": [hatch], "addPoints": [[205, 5]] })).unwrap();
    s.execute("move", &json!({ "handles": refs.iter().map(|h| h.hex()).collect::<Vec<_>>(), "from": [0, 0], "to": [0, 50] })).unwrap();
    let h = only_hatch(&s);
    let mut fills: Vec<_> =
        h.loops.iter().map(|l| Bounds2::from_points(l.vertices.iter().map(|v| v.p))).map(|b| [b.min.x, b.min.y, b.width()].map(f64::round)).collect();
    fills.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert!(h.associative);
    assert_eq!(fills, [[0.0, 50.0, 20.0], [200.0, 50.0, 10.0]]);
}

/// More hidden layers than an entity's xdata has room for: the hatch says it isn't associative,
/// rather than write a record other programs refuse, or change its fill later.
#[test]
fn a_record_too_long_for_a_file_is_not_kept() {
    let layers: Vec<String> = (0..400).map(|i| format!("Services-{i:03}-{}", "x".repeat(40))).collect();
    let mut squares = vec![(0.0, 20.0, ["0"; 4])];
    squares.extend(layers.chunks(4).map(|c| (0.0, 10.0, [c[0].as_str(), &c[1], &c[2], &c[3]])));
    let (mut s, refs, _) = blocks_seen(&squares, &["NEAR"], &layers, &[]);
    s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "ANSI31" })).unwrap();
    assert!(s.log.iter().any(|l| l.contains("no longer associative")), "{:?}", s.log);
    s.execute("move", &json!({ "handles": [refs[0].hex()], "from": [0, 0], "to": [50, 0] })).unwrap();
    let h = only_hatch(&s);
    let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
    assert_eq!((h.associative, b.min.x.round(), b.width().round()), (false, 0.0, 20.0));
    let text: usize = s.doc().unwrap().model.iter().flat_map(|e| &e.common.xdata).map(|t| t.value.len()).sum();
    assert!(text < 16 * 1024);
}

/// A rename that makes the record longer than a file may hold: the hatch keeps its shape and says
/// it isn't associative, rather than keep a record other programs refuse.
#[test]
fn a_rename_that_makes_the_record_too_long_unlinks_the_hatch() {
    // 100 names of 118 bytes: 12,200 bytes of record, 88 under the limit.
    let layers: Vec<String> = (0..100).map(|i| format!("Services-{i:03}-{}", "x".repeat(105))).collect();
    let mut squares = vec![(0.0, 20.0, ["0"; 4])];
    squares.extend(layers.chunks(4).map(|c| (0.0, 10.0, [c[0].as_str(), &c[1], &c[2], &c[3]])));
    let (mut s, refs, _) = blocks_seen(&squares, &["NEAR"], &layers, &[]);
    s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "ANSI31" })).unwrap();
    assert!(only_hatch(&s).associative && !s.log.iter().any(|l| l.contains("no longer associative")), "{:?}", s.log);
    s.execute("layer.set", &json!({ "name": layers[0], "newName": "L".repeat(255) })).unwrap();
    assert!(s.log.iter().any(|l| l.contains("no longer associative")), "{:?}", s.log);
    s.execute("move", &json!({ "handles": [refs[0].hex()], "from": [0, 0], "to": [50, 0] })).unwrap();
    let h = only_hatch(&s);
    let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
    assert_eq!((h.associative, b.min.x.round(), b.width().round()), (false, 0.0, 20.0));
    let text: usize = s.doc().unwrap().model.iter().flat_map(|e| &e.common.xdata).map(|t| t.value.len() + 4).sum();
    assert!(text < 12 * 1024, "{text}");
}

/// Many hidden layers merged into one: the record names it once, so it doesn't outgrow a file.
#[test]
fn merging_many_frozen_layers_into_one_keeps_the_link() {
    let layers: Vec<String> = (0..100).map(|i| format!("Services-{i:03}")).collect();
    let mut squares = vec![(0.0, 20.0, ["0"; 4])];
    squares.extend(layers.chunks(4).map(|c| (0.0, 10.0, [c[0].as_str(), &c[1], &c[2], &c[3]])));
    let (mut s, refs, _) = blocks_seen(&squares, &["NEAR"], &layers, &[]);
    s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "ANSI31" })).unwrap();
    let all = "L".repeat(255);
    s.execute("layer.new", &json!({ "name": all })).unwrap();
    s.execute("laymrg", &json!({ "from": layers, "to": all })).unwrap();
    s.execute("move", &json!({ "handles": [refs[0].hex()], "from": [0, 0], "to": [50, 0] })).unwrap();
    let h = only_hatch(&s);
    let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
    assert_eq!((h.associative, b.min.x.round(), b.width().round()), (true, 50.0, 20.0), "{:?}", s.log);
}

/// Another application's xdata on the hatch uses the room the record is written in: a rename that
/// keeps the record under its own limit but takes the entity's xdata past 16K unlinks the hatch.
#[test]
fn a_rename_that_takes_all_the_xdata_past_the_entity_limit_unlinks_the_hatch() {
    // 60 names of 118 bytes: a record of 7,320 bytes and 25 for its application name.
    let layers: Vec<String> = (0..60).map(|i| format!("Services-{i:03}-{}", "x".repeat(105))).collect();
    let mut squares = vec![(0.0, 20.0, ["0"; 4])];
    squares.extend(layers.chunks(4).map(|c| (0.0, 10.0, [c[0].as_str(), &c[1], &c[2], &c[3]])));
    let (mut s, refs, _) = blocks_seen(&squares, &["NEAR"], &layers, &[]);
    let hatch = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "ANSI31" })).unwrap()["handle"].clone();
    // 8 for its name, 34 strings of 255 and one of 133: 8,951 bytes, 16,296 with the record. A
    // longer name takes 137 more.
    let mut groups: Vec<Value> = (0..34).map(|_| json!([1000, "y".repeat(255)])).collect();
    groups.push(json!([1000, "z".repeat(133)]));
    s.execute("properties.set", &json!({ "handles": [hatch], "xdata": { "ACME": groups } })).unwrap();
    assert!(only_hatch(&s).associative);
    s.execute("layer.set", &json!({ "name": layers[0], "newName": "L".repeat(255) })).unwrap();
    assert!(s.log.iter().any(|l| l.contains("no longer associative")), "{:?}", s.log);
    s.execute("move", &json!({ "handles": [refs[0].hex()], "from": [0, 0], "to": [50, 0] })).unwrap();
    let h = only_hatch(&s);
    let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
    assert_eq!((h.associative, b.min.x.round(), b.width().round()), (false, 0.0, 20.0));
}

/// The record says what the hatch is traced without, so raw xdata writes leave it as it is: a
/// changed or removed one would let a later move change the fill.
#[test]
fn raw_xdata_writes_cannot_change_the_record() {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut d = drawn();
    let hatch = d.hatch.hex();
    let xdata = |d: &mut Drawn| d.s.execute("entities", &json!({ "xdata": "CADCRAFT_HATCH_FROZEN" })).unwrap()["entities"][0]["xdata"].clone();
    let kept = xdata(&mut d);
    for other in [Value::Null, json!([]), json!([[1000, "0"]])] {
        let set = json!({ "handles": [hatch], "xdata": { "cadcraft_hatch_frozen": other } });
        assert!(d.s.execute("properties.set", &set).is_err(), "{set}");
    }
    // `entmod` takes a hatch's list without boundaries, so only the `-3` group decides here.
    let entmod = |d: &mut Drawn, app: &str| {
        let code = format!(r#"(entmod (list (cons -1 (handent "{hatch}")) '(0 . "HATCH") '(91 . 0) '(-3 {app})))"#);
        d.s.execute("lisp", &json!({ "code": code })).unwrap()["value"].clone()
    };
    for app in [r#"("CADCRAFT_HATCH_FROZEN")"#, r#"("CADCRAFT_HATCH_FROZEN" (1000 . "0"))"#] {
        assert_eq!(entmod(&mut d, app), "nil", "{app}");
    }
    assert_eq!(xdata(&mut d), kept);
    // Given back as it is, beside another application's data, it is accepted.
    d.run("properties.set", json!({ "handles": [hatch], "xdata": kept }));
    d.run("properties.set", json!({ "handles": [hatch], "xdata": { "ACME": [[1000, "x"]] } }));
    d.move_block(100.0);
    assert_eq!(d.fill(), (100.0, 20.0));
    // The same list with another application's data is taken.
    assert_ne!(entmod(&mut d, r#"("ACME" (1000 . "y"))"#), "nil");
}
