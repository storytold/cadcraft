//! After an edit the canvas brings its display list up to date with only the objects that changed
//! (`rebuild_changed`): the list has to be the one a full build of the edited drawing makes.

use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::{Block, Circle, Common, Drawing, Entity, EntityKind, HVal, Handle, Hatch, HatchLoop, Image, Insert, Line, Raster};
use cadcraft_doc::{RayLine, Space, Text, Wipeout};
use cadcraft_geom::{Bounds2, Mat3, PolyVertex, Vec2, Vec3};
use cadcraft_render::{DisplayList, Kind, Options, Updated, build, rebuild_changed};

const VIEW: f64 = 100.0;

fn opts() -> Options {
    Options { tolerance: 0.05, min_dash: 0.1, view_height: VIEW, on_screen: true, transparency: true, ..Options::default() }
}

/// One object of each kind of primitive a list holds, by `i`; some draw nothing.
fn object(i: usize) -> EntityKind {
    let at = Vec2::new((i % 37) as f64 * 10.0, (i / 37) as f64 * 10.0);
    let p = at.to3(0.0);
    let square = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)].map(|(x, y)| at + Vec2::new(x, y));
    let line = EntityKind::Line(Line { a: p, b: (at + Vec2::new(7.0, 3.0)).to3(0.0) });
    match i % 11 {
        0 => EntityKind::Circle(Circle { center: p, radius: 1.0 + (i % 5) as f64 }),
        1 => EntityKind::Hatch(Hatch {
            solid: i.is_multiple_of(2),
            pattern: if i.is_multiple_of(2) { "SOLID" } else { "ANSI31" }.into(),
            loops: vec![HatchLoop { vertices: square.map(PolyVertex::new).to_vec(), outer: true, boundary_flags: None, sources: Vec::new() }],
            scale: 4.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        }),
        2 => EntityKind::Wipeout(Wipeout { boundary: square.to_vec() }),
        3 => EntityKind::Image(Image {
            insert: p,
            u: Vec3::new(2.0, 0.0, 0.0),
            v: Vec3::new(0.0, 2.0, 0.0),
            size: Vec2::new(2.0, 2.0),
            path: "map.png".into(),
            ..Image::default()
        }),
        4 if i.is_multiple_of(3) => EntityKind::XLine(RayLine { base: p, dir: Vec3::new(1.0, 0.0, 0.0) }),
        5 => EntityKind::Point(cadcraft_doc::Point { p, angle: 0.0 }),
        6 => EntityKind::Insert(Insert { block: "B".into(), insert: p, ..Insert::default() }),
        // A block that isn't there: nothing to draw.
        7 => EntityKind::Insert(Insert { block: "GONE".into(), insert: p, ..Insert::default() }),
        8 => EntityKind::Text(Text {
            insert: p,
            align_pt: None,
            height: 2.0,
            value: format!("No. {i}"),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        }),
        _ => line,
    }
}

fn drawing(n: usize) -> Drawing {
    let mut d = Drawing::new_imperial();
    let mut b = Block::new("B");
    for (i, k) in [object(9), object(12), object(1)].into_iter().enumerate() {
        b.entities.push(Entity { handle: Handle(0xF000_0000 + i as u64), common: Common::default(), kind: k });
    }
    d.blocks.insert("B".into(), Arc::new(b));
    d.rasters.insert("map.png", Arc::new(Raster::new(2, 2, vec![255; 16]).unwrap()));
    for i in 0..n {
        d.add(&Space::Model, Common::default(), object(i)).unwrap();
    }
    d
}

#[track_caller]
fn same(got: &DisplayList, want: &DisplayList) {
    assert_eq!(got.prims.len(), want.prims.len());
    if let Some(i) = (0..want.prims.len()).find(|i| got.prims[*i] != want.prims[*i]) {
        panic!("primitive {i}: {:?} is not {:?}", got.prims[i], want.prims[i]);
    }
    assert!(got.verts == want.verts, "vertices");
    assert!(got.tris == want.tris, "triangles");
    assert!(got.images == want.images, "images");
    assert_eq!(got.bounds, want.bounds);
    assert_eq!((got.truncated, got.undashed), (want.truncated, want.undashed));
    assert!(got.expanded >= want.expanded);
}

fn update(list: &mut DisplayList, before: &Drawing, after: &Drawing) -> bool {
    rebuild_changed(list, before, after, &Space::Model, &opts(), VIEW) != Updated::No
}

/// `edit` made to a drawing of `n` objects, and taken back again.
#[track_caller]
fn check(n: usize, edit: impl Fn(&mut Drawing, &[Handle])) {
    let before = drawing(n);
    let mut after = before.clone();
    edit(&mut after, &before.model.handles());
    let (old, new) = (build(&before, &Space::Model, &opts()), build(&after, &Space::Model, &opts()));
    let mut list = old.clone();
    assert!(update(&mut list, &before, &after));
    same(&list, &new);
    assert!(update(&mut list, &after, &before), "the undo");
    same(&list, &old);
}

fn shift(e: &mut Entity) {
    e.kind.transform(&Mat3::translate(Vec2::new(3.0, -4.0)));
}

#[test]
fn the_sample_draws_every_kind_of_primitive() {
    let list = build(&drawing(60), &Space::Model, &opts());
    let kinds: [fn(&Kind) -> bool; 6] = [
        |k| *k == Kind::Polyline,
        |k| *k == Kind::Tris,
        |k| *k == Kind::Mask,
        |k| *k == Kind::Point,
        |k| matches!(k, Kind::Infinite { .. }),
        |k| matches!(k, Kind::Image { .. }),
    ];
    assert!(kinds.iter().all(|is| list.prims.iter().any(|p| is(&p.kind))));
}

#[test]
fn each_object_recoloured_moved_and_erased_alone() {
    for i in 0..60 {
        check(60, |d, h| {
            d.model.modify(h[i], |e| e.common.color = Color::Index(3));
        });
        check(60, |d, h| {
            d.model.modify(h[i], shift);
        });
        check(60, |d, h| {
            d.model.remove(h[i]);
        });
        // Drawn as something else: other primitives, in the same place of the drawing order.
        check(60, |d, h| {
            d.model.modify(h[i], |e| e.kind = object(i + 4));
        });
    }
}

#[test]
fn many_objects_at_once() {
    for (n, step) in [(60, 7), (900, 2), (900, 40), (900, 1)] {
        let some = |h: &[Handle]| h.iter().copied().step_by(step).collect::<Vec<_>>();
        check(n, |d, h| some(h).into_iter().for_each(|h| assert!(d.model.modify(h, shift))));
        check(n, |d, h| some(h).into_iter().for_each(|h| assert!(d.model.remove(h).is_some())));
        check(n, |d, h| {
            for i in 0..some(h).len() {
                d.add(&Space::Model, Common::default(), object(i)).unwrap();
            }
        });
    }
}

/// One edit after another on the same list, as the canvas has it, with some taken back.
#[test]
fn a_run_of_mixed_edits() {
    let mut steps = vec![drawing(300)];
    let mut list = build(&steps[0], &Space::Model, &opts());
    let mut seed = 7u64;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % n
    };
    for _ in 0..150 {
        let before = steps.last().unwrap().clone();
        let mut after = before.clone();
        if steps.len() > 1 && random(4) == 0 {
            steps.pop();
            after = steps.last().unwrap().clone();
        } else {
            for _ in 0..=random(9) {
                let h = after.model.handles()[random(after.model.len())];
                let k = object(random(500));
                match random(4) {
                    0 => assert!(after.model.remove(h).is_some()),
                    1 => assert!(after.model.modify(h, |e| e.kind = k)),
                    2 => assert!(after.model.modify(h, shift)),
                    _ => {
                        after.add(&Space::Model, Common::default(), k).unwrap();
                    }
                }
            }
            steps.push(after.clone());
        }
        assert!(update(&mut list, &before, &after));
        same(&list, &build(&after, &Space::Model, &opts()));
    }
}

/// What the objects that did not change are drawn from has changed: nothing is done.
#[test]
fn an_edit_that_reaches_other_objects_is_left_to_a_full_build() {
    let before = drawing(60);
    let first = before.model.handles()[0];
    let edits: [(&str, fn(&mut Drawing, Handle)); 7] = [
        ("a drawing variable", |d, _| d.header.set("LTSCALE", HVal::Real(3.0))),
        ("a block", |d, _| {
            Arc::make_mut(d.blocks.get_mut("B").unwrap()).base = Vec3::new(1.0, 0.0, 0.0);
        }),
        ("a new block", |d, _| {
            d.blocks.insert("GONE".into(), Arc::new(Block::new("GONE")));
        }),
        ("an image loaded", |d, _| d.rasters.remove("map.png")),
        ("an object hidden", |d, h| {
            d.hidden_objects.insert(h);
        }),
        ("the drawing order", |d, h| {
            d.model.bring_to_front(h);
        }),
        ("a text style", |d, _| d.text_styles[0].height = 0.5),
    ];
    for (what, edit) in edits {
        let mut after = before.clone();
        edit(&mut after, first);
        let old = build(&before, &Space::Model, &opts());
        let mut list = old.clone();
        assert!(!update(&mut list, &before, &after), "{what}");
        same(&list, &old);
    }
}

/// Points sized by the view are drawn again when it has zoomed since.
#[test]
fn points_sized_by_the_view_follow_its_zoom() {
    let mut before = drawing(60);
    before.header.set("PDMODE", HVal::Int(3));
    let mut after = before.clone();
    after.model.modify(before.model.handles()[0], shift);
    let mut list = build(&before, &Space::Model, &opts());
    assert_eq!(rebuild_changed(&mut list, &before, &after, &Space::Model, &opts(), 50.0), Updated::No);
    assert!(update(&mut list, &before, &after));
    same(&list, &build(&after, &Space::Model, &opts()));
}

/// A list that left block contents out still takes an edit in.
#[test]
fn a_list_cut_at_a_limit_shows_the_edit() {
    let before = drawing(60);
    let h = before.model.handles();
    let mut list = build(&before, &Space::Model, &opts());
    list.truncated = true;
    let mut moved = before.clone();
    moved.model.modify(h[9], shift);
    assert!(update(&mut list, &before, &moved));
    let mut erased = moved.clone();
    erased.model.remove(h[9]);
    assert!(update(&mut list, &moved, &erased));
    assert!(list.truncated);
    assert_eq!(list.prims, build(&erased, &Space::Model, &opts()).prims);
}

/// Runs past a dash limit are drawn continuous. Which ones, and how many, depends on every other
/// run, so such an edit is left to a full build.
#[test]
fn dash_limits_are_left_to_a_full_build() {
    let mut empty = Drawing::new_imperial();
    // 1,024 elements in a period of 1: a line of 1,950 visits nearly 2,000,000 of them.
    let mut pattern = vec![1.0 / 1024.0];
    pattern.resize(1024, -1.0 / 1024.0);
    empty.linetypes.push(cadcraft_doc::Linetype::simple("FINE", "", &pattern));
    empty.linetypes.push(cadcraft_doc::Linetype::simple("LONG", "", &[0.5, -0.25]));
    let add = |d: &mut Drawing, linetype: &str, len: f64| {
        let common = Common { linetype: linetype.into(), ..Common::default() };
        let y = d.model.len() as f64;
        d.add(&Space::Model, common, EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(len, y, 0.0) })).unwrap()
    };
    let o = Options::default();
    let update = |list: &mut DisplayList, a: &Drawing, b: &Drawing| rebuild_changed(list, a, b, &Space::Model, &o, 0.0) != Updated::No;
    // The whole build's limit: one more line than it has dashes for.
    let mut fits = empty.clone();
    let mut last = Handle(0);
    while build(&fits, &Space::Model, &o).undashed == 0 {
        last = add(&mut fits, "FINE", 1950.0);
        assert!(fits.model.len() < 100);
    }
    let past = fits.clone();
    fits.model.remove(last);
    let mut list = build(&fits, &Space::Model, &o);
    assert_eq!(list.undashed, 0);
    assert!(!update(&mut list, &fits, &past));
    // One run's limit: erased, it is no longer counted.
    let mut long = empty.clone();
    let h = add(&mut long, "LONG", 750_000.75);
    let mut list = build(&long, &Space::Model, &o);
    assert_eq!(list.undashed, 1);
    assert!(!update(&mut list, &long, &empty));
    let mut list = build(&empty, &Space::Model, &o);
    assert!(!update(&mut list, &empty, &long), "{h:?}");
}

/// The bounds take in the part of a cut image that shows, which its corners don't tell.
#[test]
fn bounds_with_a_cut_image_are_left_to_a_full_build() {
    let before = drawing(60);
    let whole = build(&before, &Space::Model, &opts());
    let mut list = whole.clone();
    let square = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)].map(|(x, y)| Vec2::new(x, y));
    list.images[0].clips = vec![square.to_vec()];
    let at_edge = |h: &Handle| {
        let points = whole.prims.iter().filter(|p| p.handle == *h).flat_map(|p| whole.points(p));
        points.into_iter().any(|q| q.x <= whole.bounds.min.x || q.y >= whole.bounds.max.y)
    };
    let (edge, inside): (Vec<_>, Vec<_>) = before.model.handles().into_iter().partition(at_edge);
    for (h, done) in [(edge[0], false), (inside[5], true)] {
        let mut after = before.clone();
        after.model.remove(h);
        assert_eq!(update(&mut list.clone(), &before, &after), done);
    }
}

/// Objects on layers of their own, in blocks on others: BOX has a line on layer "in" and one on
/// layer 0, and OUTER draws BOX on layer "outer". Every fourth object is a reference, the others
/// are lines on ten more layers.
fn layered() -> Drawing {
    let mut d = Drawing::new_imperial();
    let on = |layer: &str| Common { layer: layer.into(), ..Common::default() };
    for l in ["in", "outer", "ref", "tag"] {
        d.ensure_layer(l);
    }
    let insert =
        |block: &str, i: usize| EntityKind::Insert(Insert { block: block.into(), insert: Vec3::new(i as f64 * 9.0, 40.0, 0.0), ..Insert::default() });
    let mut handle = 0xF000_0000;
    let mut part = |layer: &str, kind: EntityKind| {
        handle += 1;
        Entity { handle: Handle(handle), common: on(layer), kind }
    };
    let blocks = [("BOX", vec![part("in", object(9)), part("0", object(10))]), ("OUTER", vec![part("outer", insert("BOX", 0))])];
    for (name, parts) in blocks {
        let mut b = Block::new(name);
        parts.into_iter().for_each(|e| b.entities.push(e));
        d.blocks.insert(name.into(), Arc::new(b));
    }
    for i in 0..120 {
        let (layer, kind) = match i % 12 {
            0 => ("ref".to_string(), insert("BOX", i)),
            4 => ("0".to_string(), insert("OUTER", i)),
            8 => ("0".to_string(), insert("BOX", i)),
            _ => (format!("L{}", i % 10), object(i)),
        };
        d.ensure_layer(&layer);
        d.add(&Space::Model, on(&layer), kind).unwrap();
    }
    d
}

/// A change to each layer in turn, and its undo: what is drawn with the layer is built again, also
/// inside blocks, and the list is the one a full build makes.
#[test]
fn a_changed_layer_redraws_what_is_on_it() {
    type Change = (&'static str, fn(&mut cadcraft_doc::Layer));
    let changes: [Change; 6] = [
        ("off", |l| l.on = false),
        ("frozen", |l| l.frozen = true),
        ("locked", |l| l.locked = true),
        ("colour", |l| l.color = Color::Index(5)),
        ("lineweight", |l| l.lineweight = cadcraft_doc::Lineweight::Mm100(50)),
        ("transparency", |l| l.transparency = 40),
    ];
    let before = layered();
    let old = build(&before, &Space::Model, &opts());
    let mut drawn_otherwise = 0;
    for name in before.layers.iter().map(|l| l.name.clone()) {
        for (what, change) in changes {
            let mut after = before.clone();
            change(after.layer_mut(&name).unwrap());
            let new = build(&after, &Space::Model, &opts());
            drawn_otherwise += usize::from(new.prims != old.prims);
            let mut list = old.clone();
            assert!(update(&mut list, &before, &after), "{name} {what}");
            same(&list, &new);
            assert!(update(&mut list, &after, &before), "{name} {what}, the undo");
            same(&list, &old);
        }
    }
    // Every layer with something on it, for most of the changes.
    assert!(drawn_otherwise > 60, "{drawn_otherwise}");
}

/// What an object on a layer that isn't in the table draws changes when the layer is added.
#[test]
fn a_layer_added_or_removed_redraws_what_is_on_it() {
    let mut before = layered();
    before.layer_mut("in").unwrap().color = Color::Index(5);
    before.layer_mut("L3").unwrap().on = false;
    let mut after = before.clone();
    after.layers.retain(|l| l.name != "in" && l.name != "L3");
    let (old, new) = (build(&before, &Space::Model, &opts()), build(&after, &Space::Model, &opts()));
    assert!(new.prims != old.prims, "the removal changes what is drawn");
    let mut list = old.clone();
    assert!(update(&mut list, &before, &after));
    same(&list, &new);
    assert!(update(&mut list, &after, &before));
    same(&list, &old);
}

/// Another current layer, colour or linetype is for objects drawn from now on, and a note on a
/// layer isn't drawn: the list says it is still the same.
#[test]
fn the_properties_of_new_objects_leave_the_list_as_it_is() {
    let before = layered();
    let old = build(&before, &Space::Model, &opts());
    let mut after = before.clone();
    after.header.set("CLAYER", HVal::Str("in".into()));
    after.header.set("CECOLOR", HVal::Int(3));
    after.layer_mut("in").unwrap().description = "Inside".into();
    let mut list = old.clone();
    let updated = rebuild_changed(&mut list, &before, &after, &Space::Model, &opts(), VIEW);
    assert_eq!(updated, Updated::Same);
    same(&list, &old);
}

/// A layer turned off makes room in a list cut at a limit, so everything is built, with what was
/// left out.
#[test]
fn a_changed_layer_builds_a_cut_list_again() {
    let before = layered();
    let mut after = before.clone();
    after.layer_mut("L3").unwrap().on = false;
    let mut list = build(&before, &Space::Model, &opts());
    list.truncated = true;
    assert!(!update(&mut list, &before, &after));
}

/// A list built for a window lacks the objects away from it. Edits there and in the window still
/// leave all that a full build draws, in its order, also what moves into the window.
#[test]
fn a_list_for_a_window_takes_edits_in_and_off_it() {
    let opts = Options { view: Some(Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(95.0, 45.0))), ..opts() };
    let n = 600;
    let before = drawing(n);
    let handles = before.model.handles();
    let old = build(&before, &Space::Model, &opts);
    assert!(old.prims.len() * 2 < build(&before, &Space::Model, &Options { view: None, ..opts.clone() }).prims.len());
    let mut after = before.clone();
    for (i, h) in handles.iter().enumerate().filter(|(i, _)| i % 7 == 0) {
        match i % 4 {
            0 => drop(after.model.remove(*h)),
            1 => assert!(after.model.modify(*h, |e| e.common.color = Color::Index(3))),
            // From the far rows into the window, and out of it.
            _ => assert!(after.model.modify(*h, |e| e.kind.transform(&Mat3::translate(Vec2::new(0.0, if i > n / 2 { -100.0 } else { 100.0 }))))),
        }
    }
    let new = build(&after, &Space::Model, &opts);
    let mut list = old.clone();
    assert_eq!(rebuild_changed(&mut list, &before, &after, &Space::Model, &opts, VIEW), Updated::Yes);
    // What the build leaves out aside, both hold the same primitives with the same points.
    let shown: std::collections::HashSet<Handle> = new.prims.iter().map(|p| p.handle).collect();
    let drawn = |l: &DisplayList| {
        let prims = l.prims.iter().filter(|p| shown.contains(&p.handle));
        prims.map(|p| (p.handle, p.color, p.len, l.points(p).to_vec())).collect::<Vec<_>>()
    };
    assert_ne!(drawn(&old), drawn(&new));
    assert_eq!(drawn(&list), drawn(&new));
}

/// A layer with many objects, changed while a window shows few of them: those away from it stay
/// out of the list, which is the one a full build makes.
#[test]
fn a_changed_layer_adds_nothing_off_the_window() {
    let opts = Options { view: Some(Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(95.0, 45.0))), ..opts() };
    let mut before = drawing(600);
    before.ensure_layer("half");
    for h in before.model.handles().iter().step_by(2) {
        assert!(before.model.modify(*h, |e| e.common.layer = "half".into()));
    }
    let mut after = before.clone();
    after.layer_mut("half").unwrap().on = false;
    let (old, new) = (build(&before, &Space::Model, &opts), build(&after, &Space::Model, &opts));
    assert!(new.prims.len() < old.prims.len());
    let mut list = old.clone();
    assert_eq!(rebuild_changed(&mut list, &before, &after, &Space::Model, &opts, VIEW), Updated::Yes);
    same(&list, &new);
    assert_eq!(rebuild_changed(&mut list, &after, &before, &Space::Model, &opts, VIEW), Updated::Yes);
    same(&list, &old);
}
