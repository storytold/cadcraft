//! EXPORTLAYOUT: the new drawing's model space looks like the layout.

use cadcraft_engine::cmd::file::set_image_decoder;
use cadcraft_engine::doc::{Drawing, Entity, EntityKind, Handle, Space, Viewport};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::raster::{RasterOptions, View, render};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

const LAYOUT: &str = "Sheet";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A new drawing with an empty layout "Sheet", model space current.
fn session() -> Session {
    crate::refedit_xref::hooks();
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = Session::new();
    run(&mut s, "new", json!({}));
    run(&mut s, "layout.new", json!({ "name": LAYOUT, "viewport": false }));
    s
}

/// The pixels of a space on a black background, `None` where nothing is drawn.
fn pixels(d: &Drawing, space: &Space, area: &Bounds2, side: u32) -> Vec<Option<[i32; 3]>> {
    let o = cadcraft_render::Options { transparency: true, tolerance: 0.0005, ..Default::default() };
    let list = cadcraft_render::build(d, space, &o);
    let view = View::fit(area, side, side, 0.0);
    let pm = render(&list, &view, &RasterOptions { antialias: false, ..RasterOptions::default() }).unwrap();
    let bg = RasterOptions::DARK_BACKGROUND;
    pm.pixels()
        .iter()
        .map(|p| (p.red(), p.green(), p.blue()))
        .map(|(r, g, b)| ((r, g, b) != (bg.0, bg.1, bg.2)).then(|| [i32::from(r), i32::from(g), i32::from(b)]))
        .collect()
}

/// The pixels of `a` without one like it in `b` within a pixel, and the number of pixels drawn.
fn missing(a: &[Option<[i32; 3]>], b: &[Option<[i32; 3]>], side: usize) -> (Vec<(usize, usize)>, usize) {
    let mut lost = Vec::new();
    let mut drawn = 0;
    for (i, p) in a.iter().enumerate() {
        let Some(p) = p else { continue };
        drawn += 1;
        let (x, y) = (i % side, i / side);
        let near = (y.saturating_sub(1)..=(y + 1).min(side - 1))
            .flat_map(|y| (x.saturating_sub(1)..=(x + 1).min(side - 1)).map(move |x| y * side + x))
            .filter_map(|n| b[n]);
        if !near.into_iter().any(|q| p.iter().zip(q).all(|(a, b)| (a - b).abs() < 24)) {
            lost.push((x, y));
        }
    }
    (lost, drawn)
}

/// The layout and the new drawing's model space look the same.
#[track_caller]
fn assert_same_picture(d: &Drawing, new: &Drawing) {
    let space = Space::Paper(LAYOUT.into());
    let area = cadcraft_render::build(d, &space, &Default::default()).bounds;
    let side = 1000;
    let (a, b) = (pixels(d, &space, &area, side), pixels(new, &Space::Model, &area, side));
    for (from, to, what) in [(&a, &b, "missing from the new drawing"), (&b, &a, "only in the new drawing")] {
        let (lost, drawn) = missing(from, to, side as usize);
        assert!(drawn > 500, "nothing to compare: {drawn} pixels");
        assert!(lost.len() * 1000 < drawn, "{} of {drawn} pixels {what}, such as {:?}", lost.len(), &lost[..lost.len().min(8)]);
    }
}

/// The drawing at `path` as the program opens it, with its images and references loaded.
fn open(path: &str) -> Drawing {
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": path }));
    s.doc().unwrap().clone()
}

fn export(s: &mut Session, dir: &TempDir, file: &str) -> (Value, Drawing) {
    let path = dir.path_str(file);
    let r = run(s, "exportlayout", json!({ "path": path, "name": LAYOUT, "overwrite": true }));
    (r, open(&path))
}

/// A viewport from `p1` to `p2` on the sheet showing model space around `center` at `scale`.
fn viewport(s: &mut Session, p1: [f64; 2], p2: [f64; 2], center: [f64; 2], scale: f64) -> Handle {
    let r = run(s, "mview", json!({ "p1": p1, "p2": p2, "layout": LAYOUT }));
    let h = Handle(u64::from_str_radix(r["viewports"][0].as_str().unwrap(), 16).unwrap());
    look(s, h, |vp| {
        vp.view_center = Vec2::new(center[0], center[1]);
        vp.view_height = vp.height / scale;
    });
    h
}

fn look(s: &mut Session, h: Handle, f: impl FnOnce(&mut Viewport)) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::Viewport(vp) = &mut e.kind else { panic!("{e:?}") };
            f(vp);
        })
        .unwrap();
}

/// Model space with objects of most kinds in 0,0 to 40,30, on several layers.
fn objects(s: &mut Session) {
    run(s, "layer.new", json!({ "name": "Walls", "color": 1 }));
    run(s, "layer.new", json!({ "name": "Doors", "color": 3 }));
    run(s, "layer.new", json!({ "name": "Notes", "color": 4 }));
    run(s, "setvar", json!({ "name": "CLAYER", "value": "Walls" }));
    run(s, "line", json!({ "points": [[0, 0], [40, 0], [40, 30], [0, 30], [0, 0]] }));
    run(s, "pline", json!({ "vertices": [[2, 2], { "p": [12, 2], "bulge": 0.5 }, [12, 8], [2, 8]], "closed": true }));
    run(s, "pline", json!({ "vertices": [[1, 28], [20, 26], [39, 28]], "width": 0.4 }));
    run(s, "setvar", json!({ "name": "CLAYER", "value": "Doors" }));
    run(s, "circle", json!({ "center": [20, 15], "radius": 6 }));
    run(s, "arc", json!({ "center": [10, 15], "radius": 5, "start": 20, "end": 250 }));
    run(s, "ellipse", json!({ "center": [30, 20], "major": [7, 2], "ratio": 0.4 }));
    run(s, "spline", json!({ "fit": [[3, 20], [10, 25], [18, 21], [30, 27], [38, 22]] }));
    run(s, "line", json!({ "points": [[0, 12], [40, 18]] }));
    run(s, "setvar", json!({ "name": "CLAYER", "value": "Notes" }));
    run(s, "text", json!({ "at": [14, 4], "text": "Plan 100", "height": 1.2, "rotation": 10 }));
    run(s, "mtext", json!({ "at": [24, 10], "text": "A note on\\Ptwo lines", "height": 0.9, "width": 12 }));
    let c = run(s, "circle", json!({ "center": [33, 7], "radius": 4 }));
    run(s, "hatch", json!({ "handles": [c["handle"]], "pattern": "ANSI31", "scale": 4 }));
    run(s, "solid", json!({ "points": [[15, 9], [18, 9], [15, 11], [18, 11]] }));
    run(s, "xline", json!({ "base": [0, 5], "angle": 40 }));
    run(s, "ray", json!({ "base": [20, 15], "through": [28, 30] }));
    run(s, "mline", json!({ "points": [[22, 2], [28, 5], [28, 12]], "scale": 0.8 }));
    run(s, "3dpoly", json!({ "points": [[1, 10, 0], [5, 12, 3], [9, 9, 1]] }));
    dimensions(s);
    blocks(s);
}

fn dimensions(s: &mut Session) {
    run(s, "dimlinear", json!({ "p1": [2, 2], "p2": [12, 2], "at": [7, 0.8] }));
    run(s, "dimaligned", json!({ "p1": [15, 20], "p2": [24, 24], "at": [18, 24] }));
    run(s, "dimradius", json!({ "center": [20, 15], "point": [26, 15], "at": [24, 14] }));
    run(s, "dimangular", json!({ "vertex": [20, 15], "p1": [26, 15], "p2": [20, 21], "at": [23, 18] }));
    run(s, "dimordinate", json!({ "feature": [12, 8], "leader": [13.5, 11] }));
    run(s, "leader", json!({ "points": [[10, 15], [13, 17], [14, 17]], "text": "Door" }));
    run(s, "mleader", json!({ "points": [[30, 20], [33, 24], [34, 24]], "text": "Lens" }));
    run(s, "tolerance", json!({ "at": [4, 5], "symbol": "position", "tol1": "%%c0.1(M)", "datums": ["A"] }));
}

/// Block DOOR (contents on layer 0 and on layers of their own, an attribute) inside block ROOM.
fn blocks(s: &mut Session) {
    let on = |s: &mut Session, layer: &str, id: &str, p: Value| {
        run(s, "setvar", json!({ "name": "CLAYER", "value": layer }));
        run(s, id, p)["handle"].clone()
    };
    let parts = [
        on(s, "0", "circle", json!({ "center": [51, 1], "radius": 1 })),
        on(s, "Doors", "circle", json!({ "center": [51, 1], "radius": 0.6 })),
        on(s, "Walls", "pline", json!({ "vertices": [[50, 0], [52, 0], [52, 2], [50, 2]], "closed": true })),
        on(s, "Notes", "attdef", json!({ "tag": "NO", "default": "7", "at": [50.8, 0.8], "height": 0.5 })),
    ];
    run(s, "block", json!({ "name": "DOOR", "base": [50, 0], "handles": parts, "keep": "delete" }));
    let inner = on(s, "Notes", "insert", json!({ "name": "DOOR", "at": [60, 0], "rotation": 30, "attribs": { "NO": "12" } }));
    let line = on(s, "Doors", "pline", json!({ "vertices": [[60, 0], [64, 4]] }));
    run(s, "block", json!({ "name": "ROOM", "base": [60, 0], "handles": [inner, line], "keep": "delete" }));
    on(s, "Walls", "insert", json!({ "name": "DOOR", "at": [16, 25], "scale": 1.5, "attribs": { "NO": "3" } }));
    on(s, "Doors", "insert", json!({ "name": "ROOM", "at": [34, 12] }));
    on(s, "Walls", "insert", json!({ "name": "ROOM", "at": [5, 9], "scale": [1.2, 0.8] }));
}

/// The sheet's own objects, and three viewports: one inside the drawing, one turned, one with a
/// many-sided outline.
fn sheet(s: &mut Session) -> [Handle; 3] {
    let a = viewport(s, [0.5, 4.2], [6.5, 7.8], [20.0, 15.0], 0.2);
    let b = viewport(s, [6.8, 4.4], [10.4, 7.6], [22.0, 14.0], 0.15);
    look(s, b, |vp| vp.twist = 0.5);
    let c = viewport(s, [0.6, 0.6], [5.0, 3.8], [22.0, 14.0], 0.12);
    run(
        s,
        "vpclip",
        json!({ "handle": c.hex(), "points": [[0.6, 0.6], [4.8, 0.9], [4.0, 2.2], [4.9, 3.7], [0.9, 3.4], [1.6, 2.0]], "layout": LAYOUT }),
    );
    run(s, "layout.set", json!({ "name": LAYOUT }));
    run(s, "setvar", json!({ "name": "CLAYER", "value": "Notes" }));
    run(s, "text", json!({ "at": [6, 1], "text": "Sheet 1", "height": 0.3 }));
    run(s, "pline", json!({ "vertices": [[0.2, 0.2], [10.7, 0.2], [10.7, 8.2], [0.2, 8.2]], "closed": true, "width": 0.03 }));
    run(s, "insert", json!({ "name": "DOOR", "at": [7, 2], "scale": 0.5 }));
    run(s, "dimlinear", json!({ "p1": [6, 2], "p2": [9, 2], "at": [7, 1.6] }));
    [a, b, c]
}

#[test]
fn the_new_drawing_looks_like_the_layout() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    objects(&mut s);
    sheet(&mut s);
    for file in ["sheet.dwg", "sheet.dxf"] {
        let (r, new) = export(&mut s, &dir, file);
        assert_eq!(r["viewports"], 3, "{r}");
        assert_same_picture(s.doc().unwrap(), &new);
    }
}

/// A viewport that looks at the model from below shows it mirrored, its texts, patterns and
/// dimensions too.
#[test]
fn a_view_from_below_stays_mirrored() {
    let dir = TempDir::new("exportlayout");
    for (file, twist) in [("below.dwg", 0.0), ("below.dxf", 0.4)] {
        let mut s = session();
        objects(&mut s);
        let h = viewport(&mut s, [0.5, 0.5], [10.4, 7.6], [20.0, 15.0], 0.2);
        look(&mut s, h, |vp| (vp.from_below, vp.twist) = (true, twist));
        let (_, new) = export(&mut s, &dir, file);
        assert_same_picture(s.doc().unwrap(), &new);
    }
}

/// Dashes measure the same on the sheet at any viewport scale with PSLTSCALE on, and are as long
/// as the viewport shows them with it off, in blocks too.
#[test]
fn dashes_keep_their_length() {
    let dir = TempDir::new("exportlayout");
    for psltscale in [1, 0] {
        let mut s = session();
        run(&mut s, "linetype", json!({ "load": "DASHED" }));
        run(&mut s, "layer.new", json!({ "name": "Hidden", "color": 3, "linetype": "DASHED", "current": true }));
        run(&mut s, "line", json!({ "points": [[1, 1], [20, 3]] }));
        run(&mut s, "arc", json!({ "center": [10, 8], "radius": 4, "start": 20, "end": 250 }));
        let l = run(&mut s, "pline", json!({ "vertices": [[50, 0], [58, 2]] }));
        run(&mut s, "block", json!({ "name": "B", "base": [50, 0], "handles": [l["handle"]], "keep": "delete" }));
        run(&mut s, "insert", json!({ "name": "B", "at": [2, 12], "scale": 2 }));
        let all: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        run(&mut s, "properties.set", json!({ "handles": all, "ltscale": 0.8 }));
        viewport(&mut s, [0.5, 0.5], [9.5, 7.5], [10.0, 8.0], 0.4);
        run(&mut s, "setvar", json!({ "name": "PSLTSCALE", "value": psltscale }));
        let (_, new) = export(&mut s, &dir, "dashes.dxf");
        assert_same_picture(s.doc().unwrap(), &new);
    }
}

#[test]
fn each_viewport_keeps_its_own_layers() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    objects(&mut s);
    let [a, b, _] = sheet(&mut s);
    run(&mut s, "vplayer", json!({ "handle": a.hex(), "freeze": ["Doors"], "colors": { "Walls": 6 } }));
    run(&mut s, "vplayer", json!({ "handle": b.hex(), "freeze": ["Notes"], "colors": { "Doors": 5 } }));
    let (_, new) = export(&mut s, &dir, "layers.dxf");
    assert_same_picture(s.doc().unwrap(), &new);
}

/// Objects whose size or look comes from the drawing's settings, a style or a file.
/// A program keeps dynamic constraints on a layer that is never plotted: they stay unplotted when
/// the viewport shows that layer in its own way, which gives it another name.
#[test]
fn dynamic_constraints_stay_out_of_a_plot() {
    const LAYER: &str = "*LayerNameForDynamicConstraint";
    let mut s = session();
    run(&mut s, "line", json!({"points": [[0, 0], [4, 0]]}));
    run(&mut s, "line", json!({"points": [[0, 1], [4, 1]]}));
    let on = s.doc().unwrap().model.iter().last().unwrap().handle;
    let d = s.doc_mut().unwrap();
    d.ensure_layer(LAYER);
    d.modify_entity(on, |e| e.common.layer = LAYER.into()).unwrap();
    let v = viewport(&mut s, [0.0, 0.0], [8.0, 8.0], [2.0, 1.0], 1.0);
    run(&mut s, "vplayer", json!({ "handle": v.hex(), "colors": { LAYER: 1 } }));
    let dir = TempDir::new("export-constraint");
    let (_, new) = export(&mut s, &dir, "new.dwg");
    let options = cadcraft_render::Options::default();
    let shown = cadcraft_render::build(&new, &Space::Model, &options).prims.len();
    let plotted = cadcraft_render::build_plot(&new, &Space::Model, &options).prims.len();
    assert!(plotted > 0 && plotted < shown, "{plotted} of {shown} plotted");
}

#[test]
fn points_tables_masks_and_images_look_the_same() {
    let dir = TempDir::new("exportlayout");
    let pixels: Vec<u8> = (0..16u8).flat_map(|i| [i * 16, 255 - i * 16, 90, 255]).collect();
    let raster = cadcraft_engine::doc::Raster::new(4, 4, pixels).unwrap();
    std::fs::create_dir(dir.join("work")).unwrap();
    std::fs::create_dir(dir.join("out")).unwrap();
    std::fs::write(dir.join("work/tile.png"), cadcraft_io::raster::encode_png(&raster).unwrap()).unwrap();
    for pdsize in [0.8, 1.7] {
        let mut s = session();
        run(&mut s, "saveas", json!({ "path": dir.path_str("work/plan.dxf") }));
        run(&mut s, "imageattach", json!({ "path": "tile.png", "at": [14, 1], "width": 8, "rotation": 15 }));
        run(
            &mut s,
            "table",
            json!({ "at": [2, 14], "rows": 2, "cols": 3, "rowHeight": 1, "colWidth": 3, "title": "Doors", "header": ["A", "B", "C"], "cells": [["1", "2", "3"], ["4", "5", "6"]] }),
        );
        run(&mut s, "text", json!({ "at": [15, 10], "text": "Hidden", "height": 1 }));
        run(&mut s, "wipeout", json!({ "points": [[16, 9], [18, 9], [18, 12], [16, 12]] }));
        run(&mut s, "point", json!({ "points": [[2, 3], [5, 3], [8, 3], [20, 11]] }));
        run(&mut s, "setvar", json!({ "name": "PDMODE", "value": 35 }));
        run(&mut s, "setvar", json!({ "name": "PDSIZE", "value": pdsize }));
        viewport(&mut s, [0.5, 0.5], [6.5, 7.5], [10.0, 8.0], 0.4);
        let b = viewport(&mut s, [7.0, 0.5], [10.0, 7.5], [14.0, 8.0], 0.25);
        look(&mut s, b, |vp| vp.twist = -0.6);
        let (_, new) = export(&mut s, &dir, "out/new.dwg");
        assert_same_picture(s.doc().unwrap(), &new);
    }
}

/// Annotative objects come at the size each viewport shows them, and one that does not support
/// a viewport's scale stays out of it.
#[test]
fn annotative_objects_keep_their_paper_size() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    run(&mut s, "style", json!({ "name": "Notes", "annotative": true, "current": true }));
    run(&mut s, "setvar", json!({ "name": "CANNOSCALE", "value": "1:4" }));
    run(&mut s, "setvar", json!({ "name": "ANNOALLVISIBLE", "value": 0 }));
    let both = run(&mut s, "text", json!({ "at": [2, 4], "text": "BOTH", "height": 0.3 }));
    run(&mut s, "text", json!({ "at": [2, 8], "text": "FOUR", "height": 0.3 }));
    run(&mut s, "objectscale", json!({ "handles": [both["handle"]], "add": "1:8" }));
    run(&mut s, "line", json!({ "points": [[0, 0], [20, 0], [20, 12], [0, 12]] }));
    viewport(&mut s, [0.5, 0.5], [5.5, 5.0], [10.0, 6.0], 0.25);
    viewport(&mut s, [6.0, 0.5], [10.0, 5.0], [10.0, 6.0], 0.125);
    let (_, new) = export(&mut s, &dir, "notes.dwg");
    assert_same_picture(s.doc().unwrap(), &new);
    let texts = |t: &str| new.model.iter().filter(|e| matches!(&e.kind, EntityKind::Text(x) if x.value == t)).count();
    assert_eq!((texts("BOTH"), texts("FOUR")), (2, 1));
}

/// What a viewport cuts stays a line; what it shows whole stays the object it was, and a
/// dimension still tells the model's length after an edit.
#[test]
fn the_new_objects_can_be_edited() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    run(&mut s, "line", json!({ "points": [[-100, 5], [100, 5]] }));
    run(&mut s, "circle", json!({ "center": [10, 8], "radius": 2 }));
    run(&mut s, "dimlinear", json!({ "p1": [4, 2], "p2": [16, 2], "at": [10, 3] }));
    viewport(&mut s, [1.0, 1.0], [9.0, 7.0], [10.0, 7.0], 0.5);
    let (r, new) = export(&mut s, &dir, "edit.dwg");
    assert_eq!((&r["trimmed"], &r["clipped"]), (&json!(1), &json!(0)), "{r}");
    let one = |f: &dyn Fn(&EntityKind) -> bool| new.model.iter().find(|e| f(&e.kind)).unwrap_or_else(|| panic!("{:?}", new.model)).kind.clone();
    let EntityKind::Line(l) = one(&|k| matches!(k, EntityKind::Line(_))) else { unreachable!() };
    let ends = [l.a.x.min(l.b.x), l.a.x.max(l.b.x)];
    assert!((ends[0] - 1.0).abs() < 1e-6 && (ends[1] - 9.0).abs() < 1e-6, "the line ends at the viewport's edges: {l:?}");
    let EntityKind::Circle(c) = one(&|k| matches!(k, EntityKind::Circle(_))) else { unreachable!() };
    assert!((c.radius - 1.0).abs() < 1e-9, "{c:?}");
    let EntityKind::Dimension(dm) = one(&|k| matches!(k, EntityKind::Dimension(_))) else { unreachable!() };
    let g = cadcraft_render::dimension_in(&new, &dm);
    assert!(g.mtext.starts_with("12"), "the model's length, not the sheet's: {}", g.mtext);
}

/// Neither the sheet nor a viewport that is off, frozen or hidden brings what is not shown.
#[test]
fn what_the_layout_hides_stays_out() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    for l in ["Off", "Frozen", "Seen"] {
        run(&mut s, "layer.new", json!({ "name": l, "current": true }));
        run(&mut s, "circle", json!({ "center": [5, 5], "radius": 2 }));
    }
    run(&mut s, "layer.set", json!({ "name": "Off", "on": false }));
    run(&mut s, "layer.set", json!({ "name": "Frozen", "frozen": true }));
    viewport(&mut s, [1.0, 1.0], [4.0, 4.0], [5.0, 5.0], 0.5);
    let off = viewport(&mut s, [5.0, 1.0], [8.0, 4.0], [5.0, 5.0], 0.5);
    run(&mut s, "mview", json!({ "option": "off", "handles": [off.hex()], "layout": LAYOUT }));
    let (r, new) = export(&mut s, &dir, "hidden.dxf");
    let circles: Vec<_> = new.model.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).map(|e| e.common.layer.clone()).collect();
    assert_eq!(circles, ["Seen"], "{r}");
    assert_eq!(r["viewports"], 1, "{r}");
    assert_same_picture(s.doc().unwrap(), &new);
}

/// The new drawing doesn't need the files of the references it shows.
#[test]
fn external_references_become_part_of_the_new_drawing() {
    let dir = TempDir::new("exportlayout");
    let mut site = session();
    run(&mut site, "layer.new", json!({ "name": "Trees", "color": 3, "current": true }));
    run(&mut site, "circle", json!({ "center": [5, 5], "radius": 3 }));
    run(&mut site, "layer.new", json!({ "name": "Paths", "color": 2, "current": true }));
    run(&mut site, "line", json!({ "points": [[0, 0], [12, 9]] }));
    run(&mut site, "saveas", json!({ "path": dir.path_str("site.dxf") }));
    let mut s = session();
    run(&mut s, "saveas", json!({ "path": dir.path_str("host.dxf") }));
    run(&mut s, "xattach", json!({ "path": "site.dxf", "at": [0, 0] }));
    let a = viewport(&mut s, [0.5, 0.5], [5.0, 5.0], [6.0, 5.0], 0.4);
    viewport(&mut s, [5.5, 0.5], [10.0, 5.0], [6.0, 5.0], 0.3);
    run(&mut s, "vplayer", json!({ "handle": a.hex(), "freeze": ["site|Paths"], "colors": { "site|Trees": 1 } }));
    let before = s.doc().unwrap().clone();
    let (r, _) = export(&mut s, &dir, "alone.dwg");
    assert_eq!(r["bound"], json!(["site"]), "{r}");
    std::fs::remove_file(dir.join("site.dxf")).unwrap();
    let new = open(&dir.path_str("alone.dwg"));
    assert!(new.blocks.values().all(|b| b.xref_path.is_none()));
    assert_same_picture(&before, &new);
    assert!(s.doc().unwrap().blocks.values().any(|b| b.xref_path.is_some()), "the open drawing keeps its reference");
}

#[test]
fn the_open_drawing_and_its_file_stay_as_they_are() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    objects(&mut s);
    sheet(&mut s);
    run(&mut s, "saveas", json!({ "path": dir.path_str("plan.dxf") }));
    let (before, file) = (s.doc().unwrap().clone(), std::fs::read(dir.join("plan.dxf")).unwrap());
    export(&mut s, &dir, "new.dxf");
    assert!(*s.doc().unwrap() == before, "the drawing is not changed");
    let e = s.execute("exportlayout", &json!({ "path": dir.path_str("plan.dxf") })).unwrap_err().to_string();
    assert!(e.contains("is open"), "{e}");
    let e = s.execute("exportlayout", &json!({ "path": dir.path_str("plan.pdf") })).unwrap_err().to_string();
    assert!(e.contains(".dwg or .dxf"), "{e}");
    assert_eq!(std::fs::read(dir.join("plan.dxf")).unwrap(), file);
    let e = s.execute("exportlayout", &json!({ "path": dir.path_str("x.dxf"), "name": "Nope" })).unwrap_err().to_string();
    assert!(e.contains("Nope"), "{e}");
    assert!(!dir.join("x.dxf").exists());
}

/// The area of the room labels in `d`, as drawn.
fn areas(d: &Drawing) -> Vec<String> {
    let inserts = d.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None });
    inserts.flat_map(|i| &i.attribs).filter(|a| a.tag == "AREA").map(|a| a.text.value.clone()).collect()
}

/// A room label tells the area of the room, not of its outline on the sheet, also once the new
/// drawing is opened, and in the unit it had.
#[test]
fn room_labels_keep_what_the_sheet_shows() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    run(&mut s, "setvar", json!({ "name": "INSUNITS", "value": 6 }));
    let room = run(&mut s, "pline", json!({ "points": [[0, 0], [5, 0], [5, 4], [0, 4]], "closed": true }));
    let outline = room["handle"].as_str().or_else(|| room["handles"][0].as_str()).unwrap().to_string();
    run(&mut s, "roomtag", json!({ "block": "Starter", "height": 0.3, "outline": outline }));
    let shown = areas(s.doc().unwrap());
    assert!(shown.len() == 1 && shown[0].starts_with("20"), "{shown:?}");
    // Twice on the sheet, 10 mm to the metre.
    viewport(&mut s, [1.0, 1.0], [61.0, 51.0], [2.5, 2.0], 10.0);
    viewport(&mut s, [70.0, 1.0], [130.0, 51.0], [2.5, 2.0], 10.0);
    let (_, new) = export(&mut s, &dir, "rooms.dxf");
    assert_eq!(areas(&new), [shown[0].clone(), shown[0].clone()]);
    let unit = |d: &Drawing| -> Vec<String> {
        let all = d.blocks.values().flat_map(|b| b.entities.iter());
        let mut v: Vec<String> = all.filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.value.clone()) } else { None }).collect();
        v.sort();
        v.dedup();
        v
    };
    assert!(unit(&new).contains(&"m²".to_string()) && !unit(&new).contains(&"ft²".to_string()), "{:?}", unit(&new));
}

/// A dimension and a hatch of the sheet go on following the objects they were made on, which have
/// other handles in the new drawing, and opening it from the command moves nothing.
#[test]
fn what_is_drawn_on_the_sheet_stays_attached_to_its_own_objects() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    // Left out of the new drawing, so what is drawn on the sheet can't keep its handles by chance.
    for r in 1..4 {
        run(&mut s, "circle", json!({ "center": [0, 0], "radius": r }));
    }
    run(&mut s, "layout", json!({ "option": "set", "name": LAYOUT }));
    run(&mut s, "setvar", json!({ "name": "DIMASSOC", "value": 2 }));
    let line = |s: &mut Session, i: i32| {
        let r = run(s, "line", json!({ "points": [[0, i], [3 + i, i]] }));
        r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap().to_string()
    };
    let first = line(&mut s, 0);
    for i in 1..6 {
        line(&mut s, i);
    }
    run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [3, 0], "at": [1, -1] }));
    let edge = run(&mut s, "pline", json!({ "points": [[0, 7], [2, 7], [2, 9], [0, 9]], "closed": true }));
    let edge = edge["handle"].as_str().or_else(|| edge["handles"][0].as_str()).unwrap().to_string();
    run(&mut s, "hatch", json!({ "handles": [edge], "pattern": "SOLID" }));
    let on_sheet = |s: &Session| s.doc().unwrap().layout(LAYOUT).unwrap().entities.iter().map(|e| (**e).clone()).collect::<Vec<Entity>>();
    let attached = |ents: &[Entity]| -> (Vec<Handle>, Vec<Handle>) {
        let dims = ents.iter().filter_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(&d.assoc) } else { None });
        let hatches = ents.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(&h.loops) } else { None });
        (dims.flatten().map(|a| a.handle).collect(), hatches.flatten().flat_map(|l| l.sources.clone()).collect())
    };
    let (dims, hatches) = attached(&on_sheet(&s));
    assert!(dims.iter().all(|h| h.hex() == first) && dims.len() == 2 && hatches.len() == 1, "{dims:?} {hatches:?}");

    let path = dir.path_str("sheet.dxf");
    for typed in ["EXPORTLAYOUT", &path, "Y"] {
        s.cmdline(typed).unwrap();
    }
    let new = s.doc().unwrap().clone();
    assert!(!new.model.is_empty() && new.layouts.iter().all(|l| l.entities.iter().count() <= 1), "the new drawing is open");
    let ents: Vec<Entity> = new.model.iter().map(|e| (**e).clone()).collect();
    let dim = ents.iter().find_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d.clone()) } else { None }).unwrap();
    assert!(((dim.p13.x - dim.p14.x).abs() - 3.0).abs() < 1e-9 && dim.p13.y.abs() < 1e-9, "{dim:?}");
    let (dims, hatches) = attached(&ents);
    let first = new.model.iter().find(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == 0.0)).unwrap().handle;
    let edge = new.model.iter().find(|e| matches!(e.kind, EntityKind::LwPolyline(_))).unwrap().handle;
    assert_eq!((dims, hatches), (vec![first; 2], vec![edge]));
    // It follows its line.
    run(&mut s, "move", json!({ "handles": [first.hex()], "from": [0, 0], "to": [0, -5] }));
    let moved = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d.p13.y) } else { None });
    assert_eq!(moved, Some(-5.0));
}

/// Attached to an object that is not on the sheet, it stays as it is drawn.
#[test]
fn what_is_attached_to_an_object_left_out_is_let_go() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    let hidden = run(&mut s, "circle", json!({ "center": [0, 0], "radius": 1 }));
    run(&mut s, "layout", json!({ "option": "set", "name": LAYOUT }));
    let gone = Handle::parse_hex(hidden["handle"].as_str().or_else(|| hidden["handles"][0].as_str()).unwrap()).unwrap();
    run(&mut s, "line", json!({ "points": [[0, 0], [3, 0]] }));
    run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [3, 0], "at": [1, -1] }));
    let d = s.doc_mut().unwrap();
    let dim = d.layout(LAYOUT).unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    let snap = cadcraft_engine::doc::AssocSnap::Center;
    d.modify_entity(dim, |e| {
        let EntityKind::Dimension(dm) = &mut e.kind else { panic!() };
        dm.assoc = vec![cadcraft_engine::doc::DimAssoc { point: "p13".into(), handle: gone, snap }];
    })
    .unwrap();
    let (_, new) = export(&mut s, &dir, "gone.dxf");
    let dm = new.model.iter().find_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d.clone()) } else { None }).unwrap();
    assert!(dm.assoc.is_empty() && dm.p13.x.abs() < 1e-9 && (dm.p14.x - 3.0).abs() < 1e-9, "{dm:?}");
}

/// Without the command line's question a file is replaced only when the call says so.
#[test]
fn a_call_replaces_a_file_only_when_told_to() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    objects(&mut s);
    sheet(&mut s);
    let taken = dir.path_str("taken.dxf");
    std::fs::write(&taken, b"old").unwrap();
    for p in [json!({ "path": taken }), json!({ "path": taken, "overwrite": false })] {
        let e = s.execute("exportlayout", &p).unwrap_err().to_string();
        assert!(e.contains("overwrite"), "says how: {e}");
        assert_eq!(std::fs::read(&taken).unwrap(), b"old");
    }
    run(&mut s, "exportlayout", json!({ "path": taken, "overwrite": true }));
    assert!(open(&taken).model.len() > 20);
}

#[test]
fn the_command_line_asks_for_the_file_and_offers_to_open_it() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    objects(&mut s);
    sheet(&mut s);
    run(&mut s, "saveas", json!({ "path": dir.path_str("plan.dxf") }));
    let open = s.docs.len();
    s.cmdline("EXPORTLAYOUT").unwrap();
    let asked = s.current_prompt().unwrap().display();
    assert!(asked.contains("plan_Sheet.dwg"), "{asked}");
    s.input(Input::Enter).unwrap();
    assert!(dir.join("plan_Sheet.dwg").exists());
    s.cmdline("N").unwrap();
    assert!(s.current_prompt().is_none());
    // The file is there now: No asks for another name, Yes replaces it.
    let taken = dir.path_str("plan_Sheet.dwg");
    std::fs::write(&taken, b"old").unwrap();
    s.cmdline("EXPORTLAYOUT").unwrap();
    s.input(Input::Text(taken.clone())).unwrap();
    s.input(Input::Enter).unwrap();
    assert_eq!(std::fs::read(&taken).unwrap(), b"old", "No is the default");
    // Spaces and quotes around the name, in any order, are not part of it.
    s.input(Input::Text(format!("\" {taken}\""))).unwrap();
    assert_eq!(std::fs::read(&taken).unwrap(), b"old", "asked about as well");
    s.cmdline("Y").unwrap();
    assert_ne!(std::fs::read(&taken).unwrap(), b"old");
    s.cmdline("Y").unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(s.docs.len(), open + 1, "the new drawing is open");
    assert!(s.doc().unwrap().model.len() > 20);
}

/// A block made for the export goes with the layer of the object in it: layer 0 can be frozen.
#[test]
fn a_frozen_layer_0_hides_nothing_else() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    run(&mut s, "layer.new", json!({ "name": "Walls", "color": 1, "current": true }));
    run(&mut s, "solid", json!({ "points": [[-5, 2], [6, 2], [-5, 5], [6, 5]] }));
    run(&mut s, "tolerance", json!({ "at": [3, 9], "symbol": "position", "tol1": "%%c0.1(M)", "datums": ["A"] }));
    run(&mut s, "layer.set", json!({ "name": "0", "frozen": true }));
    viewport(&mut s, [1.0, 1.0], [9.0, 7.0], [8.0, 6.0], 0.5);
    let (r, new) = export(&mut s, &dir, "frozen.dxf");
    assert_eq!(r["clipped"], 1, "{r}");
    assert_same_picture(s.doc().unwrap(), &new);
}

/// The short line between a multileader and its text turns with the view.
#[test]
fn a_multileader_turns_with_its_viewport() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    run(&mut s, "mleader", json!({ "points": [[2, 2], [6, 7], [7, 7]], "text": "Lens" }));
    look_at_leader(&mut s);
    let h = viewport(&mut s, [1.0, 1.0], [9.0, 7.0], [7.0, 6.0], 0.6);
    look(&mut s, h, |vp| vp.twist = std::f64::consts::FRAC_PI_2);
    let (_, new) = export(&mut s, &dir, "leader.dxf");
    assert_same_picture(s.doc().unwrap(), &new);
}

/// Make the short line of the multileaders long enough to compare.
fn look_at_leader(s: &mut Session) {
    let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::MLeader(_))).unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::MLeader(m) = &mut e.kind else { unreachable!() };
            m.dogleg = 2.0;
            m.text.as_mut().unwrap().insert.x += 2.0;
        })
        .unwrap();
}

/// The picture another application's object brought with it, whole or inside a block, leaves out
/// what a viewport freezes, in the blocks it refers to as well.
#[test]
fn pictures_of_other_objects_follow_the_viewports_layers() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    objects(&mut s);
    let common = |layer: &str| cadcraft_engine::doc::Common { layer: layer.into(), ..Default::default() };
    let insert = |block: &str, x: f64, y: f64| {
        let insert = cadcraft_geom::Vec3::new(x, y, 0.0);
        EntityKind::Insert(cadcraft_engine::doc::Insert { block: block.into(), insert, ..Default::default() })
    };
    let picture = |x: f64| {
        let line = cadcraft_engine::doc::Line { a: cadcraft_geom::Vec3::new(x, 40.0, 0.0), b: cadcraft_geom::Vec3::new(x + 6.0, 44.0, 0.0) };
        let part = |layer: &str, kind| Entity { handle: Handle(0), common: common(layer), kind };
        let graphics = vec![part("Doors", EntityKind::Line(line)), part("0", insert("ROOM", x, 40.0)), part("Walls", insert("DOOR", x, 46.0))];
        EntityKind::Unknown(cadcraft_engine::doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics })
    };
    let d = s.doc_mut().unwrap();
    d.add(&Space::Model, common("Walls"), picture(2.0)).unwrap();
    let mut block = cadcraft_engine::doc::Block::new("PROXY");
    block.entities.push(Entity { handle: Handle(0xf000), common: common("Walls"), kind: picture(0.0) });
    d.blocks.insert("PROXY".into(), std::sync::Arc::new(block));
    d.add(&Space::Model, common("Walls"), insert("PROXY", 14.0, 0.0)).unwrap();
    let a = viewport(&mut s, [0.5, 0.5], [5.0, 7.0], [12.0, 44.0], 0.17);
    run(&mut s, "vplayer", json!({ "handle": a.hex(), "freeze": ["Doors"], "colors": { "Walls": 6 } }));
    let (_, new) = export(&mut s, &dir, "proxies.dxf");
    assert_same_picture(s.doc().unwrap(), &new);
}

/// A curve given as very many short pieces is cut at the edge as any other.
#[test]
fn a_dense_polyline_is_trimmed() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    let n = 40_000;
    let vertices: Vec<[f64; 2]> = (0..=n).map(|i| f64::from(i) / f64::from(n)).map(|t| [-5.0 + 12.0 * t, 5.0 + (t * 9.0).sin()]).collect();
    run(&mut s, "pline", json!({ "vertices": vertices }));
    viewport(&mut s, [1.0, 1.0], [9.0, 7.0], [8.0, 6.0], 0.5);
    let (r, new) = export(&mut s, &dir, "dense.dxf");
    assert_eq!((&r["trimmed"], &r["clipped"]), (&json!(1), &json!(0)), "{r}");
    assert_same_picture(s.doc().unwrap(), &new);
}

/// A curve's box is measured at some of its points only: one that ends just past them, beyond the
/// viewport's edge, is still cut there.
#[test]
fn a_spline_a_little_over_the_edge_is_cut() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    // Most of the parameter range is spent at the ends, so the bulge between is measured coarsely.
    let control = [[0.0, 0.0], [0.0, 1.0], [0.0, 3.0], [8.0, 5.0], [4.0, 9.0], [0.0, 11.0], [0.0, 12.0]].map(|[x, y]| Vec2::new(x, y)).to_vec();
    let knots = vec![0.0, 0.0, 0.0, 1000.0, 1000.01, 1000.02, 1000.03, 2000.0, 2000.0, 2000.0];
    let curve = cadcraft_geom::Spline { degree: 2, knots, control, ..Default::default() };
    let far = (0..=100_000).map(|i| curve.eval(1000.0 + 0.03 * f64::from(i) / 100_000.0).x).fold(0.0, f64::max);
    let measured = curve.bounds().max.x;
    assert!(far - measured > 1e-3, "the case this test is about: {far} and {measured}");
    s.doc_mut().unwrap().add(&Space::Model, Default::default(), EntityKind::Spline(curve)).unwrap();
    let edge = (far + measured) / 2.0;
    viewport(&mut s, [1.0, 1.0], [7.0, 7.0], [edge - 7.5, 6.0], 0.4);
    let (r, new) = export(&mut s, &dir, "spline.dxf");
    assert_eq!(r["trimmed"].as_u64().unwrap() + r["clipped"].as_u64().unwrap(), 1, "{r}");
    assert_ends_at_7(&new);
}

/// Nothing of the curve in `new` shows past the right side of the viewport, at 7 on the sheet.
fn assert_ends_at_7(new: &Drawing) {
    let reach = |e: &Entity| match &e.kind {
        EntityKind::Spline(c) => {
            // Each knot span by itself, closer together toward its ends: a bulge can take a very
            // small part of the whole range.
            let spans = c.knots[c.degree..=c.control.len()].windows(2).filter(|k| k[0] < k[1]);
            let steps = if c.control.len() > 100 { 10 } else { 10_000 };
            let near = |i: i32| 10_f64.powf(-12.0 * f64::from(i) / f64::from(steps));
            spans
                .flat_map(|k| (0..=steps).flat_map(|i| [near(i), 1.0 - near(i)]).map(|t| c.eval(k[0] + (k[1] - k[0]) * t).x))
                .fold(f64::MIN, f64::max)
        }
        EntityKind::Insert(ins) => ins.clip.iter().flat_map(|c| &c.points).map(|p| p.x).fold(f64::MIN, f64::max),
        _ => f64::MIN,
    };
    let right = new.model.iter().map(|e| reach(e)).fold(f64::MIN, f64::max);
    assert!(right > 6.0 && right < 7.001, "drawn up to {right}");
}

/// A curve that runs far out and back between two of the measured points is still cut.
#[test]
fn a_spline_with_a_bulge_that_is_not_measured_is_cut() {
    let dir = TempDir::new("exportlayout");
    // The second is drawn without its bulge, but another program may draw it.
    for weights in [vec![1.0, 1e3, 1e6], vec![1.0, 1e5, 1e10]] {
        cut_bulge(&dir, weights);
    }
}

fn cut_bulge(dir: &TempDir, weights: Vec<f64>) {
    let mut s = session();
    // The weights make it reach its middle control point at the very start of the parameter range.
    let peak = 1.0 / weights[1];
    let control = [[0.0, 3.0], [16.0, 6.0], [0.0, 9.0]].map(|[x, y]| Vec2::new(x, y)).to_vec();
    let curve = cadcraft_geom::Spline { degree: 2, knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], control, weights, ..Default::default() };
    let far = (0..=100_000).map(|i| curve.eval(peak * f64::from(i) / 1e4).x).fold(0.0, f64::max);
    let measured = curve.bounds().max.x;
    assert!(far > 1.5 * measured, "the case this test is about: {far} and {measured}");
    s.doc_mut().unwrap().add(&Space::Model, Default::default(), EntityKind::Spline(curve)).unwrap();
    viewport(&mut s, [1.0, 1.0], [7.0, 7.0], [(far + measured) / 2.0 - 7.5, 6.0], 0.4);
    let (r, new) = export(&mut s, dir, "bulge.dxf");
    assert_eq!(r["trimmed"].as_u64().unwrap() + r["clipped"].as_u64().unwrap(), 1, "{r}");
    assert_ends_at_7(&new);
}

/// A curve of more pieces than are measured one by one can hide a spike between two points.
#[test]
fn a_spike_in_a_spline_of_very_many_pieces_is_cut() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    // One piece can need more points than are taken, too.
    let control = [[0.0, 0.0], [1e9, 6.0], [0.0, 12.0]].map(|[x, y]| Vec2::new(x, y)).to_vec();
    let huge = cadcraft_geom::Spline { degree: 2, knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], control, ..Default::default() };
    assert!(huge.tessellates_within(1e4) && !huge.tessellates_within(1e-4));
    // Two pieces with a gap between them, which the points drawn cross.
    let control = [[0.0, 0.0], [0.0, 1.0], [10.0, 1.0], [10.0, 2.0]].map(|[x, y]| Vec2::new(x, y)).to_vec();
    let gap = cadcraft_geom::Spline { degree: 1, knots: vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0], control, ..Default::default() };
    assert!(!gap.tessellates_within(1e-4));
    let n = 5000_u32;
    let mut control: Vec<Vec2> = (0..=n).map(|i| Vec2::new(0.0, 12.0 * f64::from(i) / f64::from(n))).collect();
    control[2501].x = 8.0;
    let knots = std::iter::once(0).chain(0..=n).chain(std::iter::once(n)).map(f64::from).collect();
    let curve = cadcraft_geom::Spline { degree: 1, knots, control, ..Default::default() };
    assert!(curve.tessellate(1e-4).iter().all(|p| p.x < 5.0), "the case this test is about");
    s.doc_mut().unwrap().add(&Space::Model, Default::default(), EntityKind::Spline(curve)).unwrap();
    // It shows x up to 5 at the viewport's right side.
    viewport(&mut s, [1.0, 1.0], [7.0, 7.0], [-2.5, 6.0], 0.4);
    let (r, new) = export(&mut s, &dir, "spike.dxf");
    assert_eq!(r["trimmed"].as_u64().unwrap() + r["clipped"].as_u64().unwrap(), 1, "{r}");
    assert_ends_at_7(&new);
}

/// Blocks are drawn only so deep in each other. What a block shows there says nothing about the
/// same block in the drawing itself.
#[test]
fn a_block_met_too_deep_is_still_looked_into_elsewhere() {
    let door = EntityKind::Insert(cadcraft_engine::doc::Insert { block: "DOOR".into(), ..Default::default() });
    // The picture of another application's object is one level more, without a block in it too.
    let line = cadcraft_engine::doc::Line { a: cadcraft_geom::Vec3::new(3.0, 40.0, 0.0), b: cadcraft_geom::Vec3::new(3.0, 46.0, 0.0) };
    let common = cadcraft_engine::doc::Common { layer: "Doors".into(), ..Default::default() };
    let graphics = vec![Entity { handle: Handle(0), common, kind: EntityKind::Line(line) }];
    let picture = EntityKind::Unknown(cadcraft_engine::doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
    for last in [door, picture] {
        look_deep(&last);
    }
}

/// With `last` in the block at the limit.
fn look_deep(last: &EntityKind) {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    objects(&mut s);
    let common = |layer: &str| cadcraft_engine::doc::Common { layer: layer.into(), ..Default::default() };
    let insert = |block: &str| EntityKind::Insert(cadcraft_engine::doc::Insert { block: block.into(), ..Default::default() });
    let d = s.doc_mut().unwrap();
    let deep = cadcraft_engine::doc::MAX_BLOCK_DEPTH;
    // Block 1 holds block 2 twice, and so on; the one at the limit holds `last` and a line.
    for n in 1..=deep {
        let mut block = cadcraft_engine::doc::Block::new(&format!("NEST{n}"));
        let line = cadcraft_engine::doc::Line { a: cadcraft_geom::Vec3::new(2.0, 40.0, 0.0), b: cadcraft_geom::Vec3::new(9.0, 46.0, 0.0) };
        let parts = if n == deep { vec![last.clone(), EntityKind::Line(line)] } else { vec![insert(&format!("NEST{}", n + 1)); 2] };
        for (i, kind) in parts.into_iter().enumerate() {
            block.entities.push(Entity { handle: Handle((0xf000 + 16 * n + i) as u64), common: common("Walls"), kind });
        }
        d.blocks.insert(format!("NEST{n}"), std::sync::Arc::new(block));
    }
    d.add(&Space::Model, common("Walls"), insert("NEST1")).unwrap();
    d.add(&Space::Model, common("Walls"), insert(&format!("NEST{deep}"))).unwrap();
    let a = viewport(&mut s, [0.5, 0.5], [5.0, 7.0], [5.0, 20.0], 0.1);
    run(&mut s, "vplayer", json!({ "handle": a.hex(), "freeze": ["Doors"] }));
    let (_, new) = export(&mut s, &dir, "deep.dxf");
    assert_same_picture(s.doc().unwrap(), &new);
    // The one placed by itself shows its door without what is frozen.
    let doors = |b: &str| new.block(b).unwrap().entities.iter().any(|e| e.common.layer == "Doors");
    let shown = new.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(&i.block) } else { None });
    let own: Vec<&String> = shown.filter(|b| b.starts_with(&format!("NEST{deep}"))).collect();
    assert_eq!(own.len(), 1);
    let door =
        new.block(own[0]).unwrap().entities.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(&i.block) } else { None }).unwrap();
    assert!(!doors(door), "{door}");
}

/// A reference that is not loaded can't become part of the new drawing: the answer names it.
#[test]
fn a_reference_that_stays_attached_is_named() {
    let dir = TempDir::new("exportlayout");
    let mut site = session();
    run(&mut site, "circle", json!({ "center": [5, 5], "radius": 3 }));
    run(&mut site, "saveas", json!({ "path": dir.path_str("site.dxf") }));
    let mut s = session();
    run(&mut s, "saveas", json!({ "path": dir.path_str("host.dxf") }));
    run(&mut s, "xattach", json!({ "path": "site.dxf", "at": [0, 0] }));
    run(&mut s, "line", json!({ "points": [[0, 0], [9, 9]] }));
    viewport(&mut s, [1.0, 1.0], [9.0, 7.0], [5.0, 5.0], 0.5);
    run(&mut s, "saveas", json!({ "path": dir.path_str("host.dxf") }));
    let (r, _) = export(&mut s, &dir, "whole.dxf");
    assert!(r.get("attached").is_none(), "{r}");
    std::fs::remove_file(dir.join("site.dxf")).unwrap();
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": dir.path_str("host.dxf") }));
    let (r, _) = export(&mut s, &dir, "part.dxf");
    assert_eq!((r.get("bound"), &r["attached"]), (None, &json!(["site"])), "{r}");
    assert!(s.log.iter().any(|l| l.contains("site") && l.contains("needs")), "{:?}", s.log);
}

/// What another program keeps with an object goes along with one that is the same in the new
/// drawing. What a viewport shows is another size, or even another kind of object (the viewport
/// itself is its border), so it doesn't take along what describes the original.
#[test]
fn only_the_sheets_own_objects_take_along_what_other_programs_keep() {
    use cadcraft_engine::doc::RawTag;
    use cadcraft_engine::doc::foreign::{Foreign, ForeignExtra, ForeignObject};
    let mut s = session();
    let model = run(&mut s, "circle", json!({ "center": [0, 0], "radius": 4 }));
    let shown = viewport(&mut s, [1.0, 1.0], [6.0, 6.0], [0.0, 0.0], 0.5);
    run(&mut s, "layout.set", json!({ "name": LAYOUT }));
    let sheet = run(&mut s, "circle", json!({ "center": [9, 4], "radius": 1 }));
    let handle = |v: &Value| Handle::parse_hex(v["handle"].as_str().unwrap()).unwrap();
    let d = s.doc_mut().unwrap();
    let mut foreign = Foreign::clone(&d.foreign);
    let tag = |code: i32, value: String| RawTag { code, value };
    for h in [handle(&model), shown, handle(&sheet)] {
        let (dictionary, record) = (d.new_handle(), d.new_handle());
        foreign.entities.insert(h, ForeignExtra { xdict: Some(dictionary), ..Default::default() });
        let entry =
            vec![tag(5, dictionary.hex()), tag(330, h.hex()), tag(100, "AcDbDictionary".into()), tag(3, "SOME_DATA".into()), tag(360, record.hex())];
        foreign.objects.push(ForeignObject { handle: dictionary, kind: "DICTIONARY".into(), tags: entry });
        let data = vec![tag(5, record.hex()), tag(330, dictionary.hex()), tag(100, "AcDbXrecord".into()), tag(1, h.hex())];
        foreign.objects.push(ForeignObject { handle: record, kind: "XRECORD".into(), tags: data });
    }
    d.foreign = foreign.into();
    let dir = TempDir::new("export-layout-extras");
    let (_, new) = export(&mut s, &dir, "a.dxf");
    let with: Vec<&EntityKind> =
        new.model.iter().filter(|e| new.foreign.entities.get(&e.handle).is_some_and(|x| x.xdict.is_some())).map(|e| &e.kind).collect();
    assert!(matches!(with.as_slice(), [EntityKind::Circle(c)] if (c.center.x - 9.0).abs() < 1e-9), "{with:?}");
}

/// An export says what a save says: other programs need the shape file of the soft insulation
/// linetype, once an object of the sheet has it.
#[test]
fn the_export_warns_of_a_shape_file_other_programs_need() {
    let dir = TempDir::new("exportlayout");
    let mut s = session();
    run(&mut s, "layout.set", json!({ "name": LAYOUT }));
    let circle = run(&mut s, "circle", json!({ "center": [9, 4], "radius": 1 }));
    let warns = |r: &Value| {
        r["warnings"]
            .as_array()
            .is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains(cadcraft_engine::doc::library::SOFT_INSULATION_SHAPE_FILE))))
    };
    let before = run(&mut s, "exportlayout", json!({ "name": LAYOUT, "path": dir.path_str("before.dxf") }));
    assert!(!warns(&before), "{before}");
    run(&mut s, "linetype", json!({ "load": "*" }));
    let circle = Handle::parse_hex(circle["handle"].as_str().unwrap()).unwrap();
    s.doc_mut().unwrap().modify_entity(circle, |e| e.common.linetype = "SOFT_INSULATION_100".into()).unwrap();
    let r = run(&mut s, "exportlayout", json!({ "name": LAYOUT, "path": dir.path_str("after.dxf") }));
    assert!(warns(&r), "{r}");
}
