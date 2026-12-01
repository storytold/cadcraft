//! A point on the layer Defpoints is shown by layer 0 (`Entity::shown_layer`): outside a block
//! the state of layer 0 decides whether it is selected and snapped to, inside a block the layer
//! of the block reference that holds it does, as for every part on layer 0. Everything else on
//! Defpoints follows that layer. AutoCAD 2022 was given the objects of these tests in the same
//! layer states, and every answer asserted here is its answer. The cells in which CADCraft
//! answers differently are marked `?` in [`LOOSE_ON_DEFPOINTS`] and are not asked.

use cadcraft_engine::doc::{Block, Common, DimKind, Dimension, Drawing, Entity, EntityKind, Handle, Insert, Line, Point, Space, Viewport};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use cadcraft_engine::snap::{mode, osnap};
use cadcraft_engine::{Session, select};
use serde_json::json;

/// A layer state the objects are asked in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// Nothing off, frozen or locked.
    Plain,
    /// Defpoints turned off.
    DefpointsOff,
    /// Defpoints frozen in the layout viewport the objects are reached through.
    DefpointsFrozenInViewport,
    /// Defpoints frozen for the drawing.
    DefpointsFrozen,
    /// Defpoints locked.
    DefpointsLocked,
    /// Layer 0 turned off.
    ZeroOff,
    /// Layer 0 frozen in the layout viewport the objects are reached through.
    ZeroFrozenInViewport,
    /// Layer 0 frozen for the drawing.
    ZeroFrozen,
    /// Layer 0 frozen for the drawing and Defpoints turned off.
    ZeroFrozenDefpointsOff,
}

/// Every [`State`], in the order the answers below are written in.
const STATES: [State; 9] = [
    State::Plain,
    State::DefpointsOff,
    State::DefpointsFrozenInViewport,
    State::DefpointsFrozen,
    State::DefpointsLocked,
    State::ZeroOff,
    State::ZeroFrozenInViewport,
    State::ZeroFrozen,
    State::ZeroFrozenDefpointsOff,
];

/// Answers in the order of [`STATES`], `y` where the object is selected and snapped to: what is
/// shown by layer 0 and by nothing else.
const BY_LAYER_0: &str = "yyyyynnnn";
/// A point on Defpoints that is not a part of a block: by layer 0, and not with Defpoints frozen
/// for the drawing.
const LOOSE_POINT: &str = "yyynynnnn";
/// A part of a block that is shown by the layer Defpoints.
const BY_DEFPOINTS: &str = "ynnnyyyyn";
/// What is on Defpoints without being a point or a part of a block: by Defpoints. In the two
/// states marked `?`, layer 0 turned off or frozen for the drawing, AutoCAD does not select it or
/// snap to it either, although it still draws it with layer 0 off. CADCraft selects it there, as
/// it did before, and the tests do not ask.
const LOOSE_ON_DEFPOINTS: &str = "ynnny?y?n";
/// What is shown by a layer that none of the states touches.
const ALWAYS: &str = "yyyyyyyyy";

/// Whether `answers` says the object is selected in `state`; `None` where it is not asked.
fn selected(answers: &str, state: State) -> Option<bool> {
    let i = STATES.iter().position(|s| *s == state).unwrap();
    match answers.as_bytes()[i] {
        b'y' => Some(true),
        b'n' => Some(false),
        _ => None,
    }
}

/// The layout the viewport of [`drawing`] is on.
fn paper() -> Space {
    Space::Paper("Layout1".into())
}

/// The viewport of [`drawing`] shows model space at 1:1, moved by this much on the sheet.
const ON_SHEET: [f64; 2] = [1000.0, 500.0];

/// Puts the layers 0 and Defpoints of `d` in `state`, freezes in its viewport the layers the
/// state freezes there, and returns those layers as a selection through the viewport gets them
/// (none in the other states, which are the same on the Model tab).
fn enter(d: &mut Drawing, state: State) -> Vec<String> {
    for name in ["0", "Defpoints"] {
        let layer = d.layer_mut(name).unwrap();
        (layer.on, layer.frozen, layer.locked) = (true, false, false);
    }
    let mut through = Vec::new();
    match state {
        State::Plain => {}
        State::DefpointsOff => d.layer_mut("Defpoints").unwrap().on = false,
        State::DefpointsFrozenInViewport => through.push("Defpoints".to_string()),
        State::DefpointsFrozen => d.layer_mut("Defpoints").unwrap().frozen = true,
        State::DefpointsLocked => d.layer_mut("Defpoints").unwrap().locked = true,
        State::ZeroOff => d.layer_mut("0").unwrap().on = false,
        State::ZeroFrozenInViewport => through.push("0".to_string()),
        State::ZeroFrozen => d.layer_mut("0").unwrap().frozen = true,
        State::ZeroFrozenDefpointsOff => {
            d.layer_mut("0").unwrap().frozen = true;
            d.layer_mut("Defpoints").unwrap().on = false;
        }
    }
    let viewport = d.space(&paper()).unwrap().iter().find(|e| matches!(e.kind, EntityKind::Viewport(_))).unwrap().handle;
    d.modify_entity(viewport, |e| {
        if let EntityKind::Viewport(vp) = &mut e.kind {
            vp.frozen_layers = through.clone();
        }
    })
    .unwrap();
    through
}

/// A line from `a` to `b`.
fn line(a: [f64; 2], b: [f64; 2]) -> EntityKind {
    EntityKind::Line(Line { a: Vec3::new(a[0], a[1], 0.0), b: Vec3::new(b[0], b[1], 0.0) })
}

/// A point at `p`.
fn point(p: [f64; 2]) -> EntityKind {
    EntityKind::Point(Point { p: Vec3::new(p[0], p[1], 0.0), angle: 0.0 })
}

/// A reference to the block `block` at `at`.
fn reference(block: &str, at: [f64; 2]) -> EntityKind {
    EntityKind::Insert(Insert { block: block.into(), insert: Vec3::new(at[0], at[1], 0.0), ..Insert::default() })
}

/// The properties of an object on `layer`.
fn on(layer: &str) -> Common {
    Common { layer: layer.into(), ..Common::default() }
}

/// Defines the block `name` in `d` from `parts`, each with its layer.
fn define(d: &mut Drawing, name: &str, parts: Vec<(EntityKind, &str)>) {
    let mut block = Block::new(name);
    for (i, (kind, layer)) in parts.into_iter().enumerate() {
        let mut part = Entity::new(Handle(i as u64 + 1), kind);
        part.common.layer = layer.into();
        block.entities.push(part);
    }
    d.blocks.insert(name.into(), std::sync::Arc::new(block));
}

/// A new drawing, which has the layers 0 and Defpoints, with the layer Work added and on it, on
/// the first layout, a viewport over the part of model space the tests draw in ([`ON_SHEET`]).
/// With `crowded`, model space also holds enough lines on Work, far from everything else, for
/// selections to go through the spatial index instead of scanning the space.
fn drawing(crowded: bool) -> Drawing {
    let mut d = Drawing::new_metric();
    d.ensure_layer("Work");
    let viewport = Viewport {
        center: Vec3::new(150.0 + ON_SHEET[0], ON_SHEET[1], 0.0),
        width: 600.0,
        height: 200.0,
        view_center: Vec2::new(150.0, 0.0),
        view_height: 200.0,
        id: 2,
        locked: false,
        frozen_layers: Vec::new(),
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        twist: 0.0,
    };
    d.add(&paper(), on("Work"), EntityKind::Viewport(viewport)).unwrap();
    if crowded {
        for i in 0..=cadcraft_engine::spatial::MIN_INDEXED {
            let x = 5000.0 + i as f64;
            d.add(&Space::Model, on("Work"), line([x, 5000.0], [x, 5001.0])).unwrap();
        }
    }
    d
}

/// What a pick at `p` takes through a viewport that freezes `through`.
fn pick(d: &Drawing, through: &[String], p: [f64; 2]) -> Option<Handle> {
    select::pick_in(d, &Space::Model, through, Vec2::new(p[0], p[1]), 0.2)
}

/// What a window from `a` to `b` takes (a crossing window with `crossing`).
fn window(d: &Drawing, through: &[String], a: [f64; 2], b: [f64; 2], crossing: bool) -> Vec<Handle> {
    select::select_window_in(d, &Space::Model, through, Bounds2::new(Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1])), crossing)
}

/// What a polygon through `corners` takes (a crossing polygon with `crossing`).
fn polygon(d: &Drawing, through: &[String], corners: &[[f64; 2]], crossing: bool) -> Vec<Handle> {
    let corners: Vec<Vec2> = corners.iter().map(|c| Vec2::new(c[0], c[1])).collect();
    select::select_polygon_in(d, &Space::Model, through, &corners, crossing)
}

/// Asserts that the object snap `modes` finds the model point `p` exactly when `yes`, for a
/// cursor 0.1 to the right of it: from paper space, on the viewport's picture of the point, in
/// every state, and on the Model tab in the states that freeze nothing in a viewport (object snap
/// inside a viewport is not given the viewport yet, #3158).
fn assert_snap(d: &Drawing, state: State, modes: u32, p: [f64; 2], yes: bool, what: &str) {
    let found = yes.then_some(Vec2::new(p[0], p[1]));
    let cursor = Vec2::new(p[0] + 0.1 + ON_SHEET[0], p[1] + ON_SHEET[1]);
    let through_viewport = osnap(d, &paper(), cursor, 0.5, modes, None, false).and_then(|hit| hit.viewport).map(|at| at.point);
    assert_eq!(through_viewport, found, "object snap from paper space on {what}");
    if !matches!(state, State::DefpointsFrozenInViewport | State::ZeroFrozenInViewport) {
        let on_the_model_tab = osnap(d, &Space::Model, Vec2::new(p[0] + 0.1, p[1]), 0.5, modes, None, false).map(|hit| hit.point);
        assert_eq!(on_the_model_tab, found, "object snap on the Model tab on {what}");
    }
}

/// `Some(h)` when `yes`.
fn when(yes: bool, h: Handle) -> Option<Handle> {
    yes.then_some(h)
}

/// `[h]` when `yes`, nothing otherwise.
fn only(yes: bool, h: Handle) -> Vec<Handle> {
    when(yes, h).into_iter().collect()
}

/// A point on Defpoints that is not a part of a block is selected, and found by object snap Node,
/// exactly where a point on layer 0 is, in every state of Defpoints but one: with Defpoints frozen
/// for the drawing it is not. A line on Defpoints follows Defpoints. By a pick, a window, a
/// crossing window and both polygons, with and without the spatial index. A fence is not asked:
/// CADCraft's tests the segments of an object, and a point drawn as a dot has none, on any layer.
#[test]
fn a_loose_point_on_defpoints_is_selected_as_one_on_layer_0() {
    for crowded in [false, true] {
        let mut d = drawing(crowded);
        let q = d.add(&Space::Model, on("Defpoints"), point([20.0, -25.0])).unwrap();
        let l = d.add(&Space::Model, on("Defpoints"), line([40.0, -25.0], [50.0, -25.0])).unwrap();
        let p0 = d.add(&Space::Model, on("0"), point([20.0, -20.0])).unwrap();
        for state in STATES {
            let through = enter(&mut d, state);
            let at = format!("{state:?}, indexed: {crowded}");
            let yes = selected(LOOSE_POINT, state).unwrap();
            assert_eq!(pick(&d, &through, [20.0, -25.0]), when(yes, q), "a pick on the point ({at})");
            assert_eq!(window(&d, &through, [19.5, -25.5], [20.5, -24.5], true), only(yes, q), "a crossing window over it ({at})");
            assert_eq!(window(&d, &through, [19.0, -26.0], [21.0, -24.0], false), only(yes, q), "a window around it ({at})");
            let around = [[19.0, -26.0], [21.0, -26.0], [21.0, -24.0], [19.0, -24.0]];
            assert_eq!(polygon(&d, &through, &around, false), only(yes, q), "a window polygon around it ({at})");
            let over = [[19.5, -25.5], [20.5, -25.5], [20.0, -24.0]];
            assert_eq!(polygon(&d, &through, &over, true), only(yes, q), "a crossing polygon over it ({at})");
            assert_snap(&d, state, mode::NOD, [20.0, -25.0], yes, &format!("the point ({at})"));
            if let Some(yes) = selected(LOOSE_ON_DEFPOINTS, state) {
                assert_eq!(pick(&d, &through, [45.0, -25.0]), when(yes, l), "a pick on the line on Defpoints ({at})");
                assert_eq!(window(&d, &through, [39.0, -26.0], [51.0, -24.0], false), only(yes, l), "a window around it ({at})");
                assert_snap(&d, state, mode::END, [40.0, -25.0], yes, &format!("the start of the line on Defpoints ({at})"));
            }
            let yes = selected(BY_LAYER_0, state).unwrap();
            assert_eq!(pick(&d, &through, [20.0, -20.0]), when(yes, p0), "a pick on the point on layer 0 ({at})");
            assert_snap(&d, state, mode::NOD, [20.0, -20.0], yes, &format!("the point on layer 0 ({at})"));
        }
    }
}

/// A point on Defpoints inside a block takes the layer of the reference that holds it, as a part
/// on layer 0 does, whatever state Defpoints is in, frozen for the drawing too. The block BQ is a
/// line on layer 0 and, 3 above its middle, a point on Defpoints. A reference to it on the layer
/// Work is selected by the point in every state, one on layer 0 where layer 0 shows, one on
/// Defpoints where Defpoints shows. The same one block deeper: BN holds a reference on layer 0 to
/// BQ, BND one on Defpoints. A pick or a crossing window on the point selects the reference, a
/// window must hold the point, and object snap Node finds it.
#[test]
fn a_point_on_defpoints_in_a_block_takes_the_layer_of_its_reference() {
    for crowded in [false, true] {
        let mut d = drawing(crowded);
        define(&mut d, "BQ", vec![(line([0.0, 0.0], [10.0, 0.0]), "0"), (point([5.0, 3.0]), "Defpoints")]);
        define(&mut d, "BN", vec![(reference("BQ", [0.0, 0.0]), "0")]);
        define(&mut d, "BND", vec![(reference("BQ", [0.0, 0.0]), "Defpoints")]);
        // Each reference with its block, its layer, where it stands and the answers of the states.
        let cases = [
            ("a reference on Work", "BQ", "Work", 0.0, ALWAYS),
            ("a reference on layer 0", "BQ", "0", 20.0, BY_LAYER_0),
            ("a reference on Defpoints", "BQ", "Defpoints", 40.0, LOOSE_ON_DEFPOINTS),
            ("a reference on Work to a block holding one on layer 0", "BN", "Work", 60.0, ALWAYS),
            ("a reference on layer 0 to a block holding one on layer 0", "BN", "0", 80.0, BY_LAYER_0),
            ("a reference on Work to a block holding one on Defpoints", "BND", "Work", 100.0, BY_DEFPOINTS),
        ];
        let placed: Vec<Handle> =
            cases.iter().map(|(_, block, layer, x, _)| d.add(&Space::Model, on(layer), reference(block, [*x, 0.0])).unwrap()).collect();
        for state in STATES {
            let through = enter(&mut d, state);
            for ((name, _, _, x, answers), r) in cases.iter().zip(&placed) {
                let (x, r) = (*x, *r);
                let Some(yes) = selected(answers, state) else { continue };
                let at = format!("{name}, {state:?}, indexed: {crowded}");
                assert_eq!(pick(&d, &through, [x + 5.0, 3.0]), when(yes, r), "a pick on the point ({at})");
                assert_eq!(window(&d, &through, [x + 4.5, 2.5], [x + 5.5, 3.5], true), only(yes, r), "a crossing window over the point ({at})");
                assert_eq!(window(&d, &through, [x - 1.0, -1.0], [x + 11.0, 1.0], false), [], "a window around the line alone ({at})");
                assert_eq!(window(&d, &through, [x - 1.0, -1.0], [x + 11.0, 4.0], false), only(yes, r), "a window around both ({at})");
                assert_eq!(pick(&d, &through, [x + 5.0, 0.0]), when(yes, r), "a pick on the line ({at})");
                assert_snap(&d, state, mode::NOD, [x + 5.0, 3.0], yes, &format!("the point ({at})"));
            }
        }
    }
}

/// A dimension like the one DIMLINEAR makes from (`x`, 5) to (`x` + 40, 15) with the dimension
/// line at y = 40, drawn by the block `block`.
fn dimension(x: f64, block: &str) -> EntityKind {
    let at = |p: [f64; 2]| Vec3::new(x + p[0], p[1], 0.0);
    EntityKind::Dimension(Dimension {
        kind: DimKind::Aligned,
        defpt: at([40.0, 40.0]),
        text_mid: Vec3::ZERO,
        p13: at([0.0, 5.0]),
        p14: at([40.0, 15.0]),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some(block.into()),
        insertion_point: Vec3::ZERO,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
    })
}

/// The block of [`dimension`] at `x`, as AutoCAD makes it for a dimension on `layer`: the two
/// extension lines, starting 2 from the measured points, and the dimension line on the
/// dimension's layer, and the three definition points on Defpoints.
fn dimension_block(d: &mut Drawing, name: &str, x: f64, layer: &'static str) {
    let parts = vec![
        (line([x, 7.0], [x, 40.18]), layer),
        (line([x + 40.0, 17.0], [x + 40.0, 40.18]), layer),
        (line([x + 0.18, 40.0], [x + 39.82, 40.0]), layer),
        (point([x, 5.0]), "Defpoints"),
        (point([x + 40.0, 15.0]), "Defpoints"),
        (point([x + 40.0, 40.0]), "Defpoints"),
    ];
    define(d, name, parts);
}

/// A dimension is selected by its definition points, which its block holds as points on
/// Defpoints, wherever the dimension itself shows: one on the layer Work in every state, one on
/// layer 0 where layer 0 shows, one on Defpoints where Defpoints shows. A pick or a crossing
/// window on the first definition point, which lies 2 below the extension line, selects the
/// dimension, and object snap Node finds the point. The crossing window is small enough to reach
/// nothing but the point: one that size beside the point takes nothing. A window that leaves the
/// point out does not take the dimension.
#[test]
fn a_dimension_is_selected_by_its_definition_points_where_its_layer_shows() {
    for crowded in [false, true] {
        let mut d = drawing(crowded);
        let cases = [
            ("a dimension on Work", "Work", 0.0, ALWAYS),
            ("one on layer 0", "0", 100.0, BY_LAYER_0),
            ("one on Defpoints", "Defpoints", 200.0, LOOSE_ON_DEFPOINTS),
        ];
        let mut placed = Vec::new();
        for (i, (_, layer, x, _)) in cases.iter().enumerate() {
            let name = format!("*D{}", i + 1);
            dimension_block(&mut d, &name, *x, layer);
            placed.push(d.add(&Space::Model, on(layer), dimension(*x, &name)).unwrap());
        }
        for state in STATES {
            let through = enter(&mut d, state);
            for ((name, _, x, answers), dim) in cases.iter().zip(&placed) {
                let (x, dim) = (*x, *dim);
                let Some(yes) = selected(answers, state) else { continue };
                let at = format!("{name}, {state:?}, indexed: {crowded}");
                assert_eq!(pick(&d, &through, [x, 5.0]), when(yes, dim), "a pick on the first definition point ({at})");
                assert_eq!(window(&d, &through, [x - 0.2, 4.8], [x + 0.2, 5.2], true), only(yes, dim), "a crossing window over it ({at})");
                assert_eq!(window(&d, &through, [x + 0.4, 4.8], [x + 0.8, 5.2], true), [], "a crossing window beside it ({at})");
                assert_eq!(window(&d, &through, [x - 2.0, 6.0], [x + 42.0, 43.0], false), [], "a window that leaves it out ({at})");
                assert_eq!(window(&d, &through, [x - 2.0, 3.0], [x + 42.0, 43.0], false), only(yes, dim), "a window around all of it ({at})");
                assert_eq!(pick(&d, &through, [x + 10.0, 40.0]), when(yes, dim), "a pick on the dimension line ({at})");
                assert_snap(&d, state, mode::NOD, [x, 5.0], yes, &format!("the first definition point ({at})"));
            }
        }
    }
}

/// Runs the drawing command `command` in `s` and puts the object it makes on Defpoints.
fn on_defpoints(s: &mut Session, command: &str, params: serde_json::Value) -> Handle {
    let r = s.execute(command, &params).unwrap();
    let h = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    s.execute("properties.set", &json!({ "handles": [h.hex()], "layer": "Defpoints" })).unwrap();
    assert_eq!(s.doc().unwrap().entity(h).unwrap().common.layer, "Defpoints");
    h
}

/// Select All takes what a pick can take: a point on Defpoints while Defpoints is turned off,
/// and not while Defpoints is frozen for the drawing. AutoCAD's takes and leaves it there too.
#[test]
fn select_all_takes_a_point_on_defpoints_where_it_is_shown() {
    let mut s = Session::new();
    let q = on_defpoints(&mut s, "point", json!({ "at": [20, -25] }));
    let all = |s: &mut Session| {
        s.execute("selectall", &json!({})).unwrap();
        s.state().unwrap().selection.clone()
    };
    assert!(all(&mut s).contains(&q), "nothing off or frozen");
    s.execute("layer.set", &json!({ "name": "Defpoints", "on": false })).unwrap();
    assert!(all(&mut s).contains(&q), "Defpoints off");
    s.execute("layer.set", &json!({ "name": "Defpoints", "on": true, "frozen": true })).unwrap();
    assert!(!all(&mut s).contains(&q), "Defpoints frozen for the drawing");
}

/// A lock goes by the point's own layer, as in AutoCAD: ERASE leaves a point on Defpoints while
/// Defpoints is locked and takes it while layer 0 is locked. The layer a point is shown by is not
/// the layer that protects it, so this holds without the change too.
#[test]
fn a_lock_goes_by_the_points_own_layer() {
    let mut s = Session::new();
    let q = on_defpoints(&mut s, "point", json!({ "at": [20, -25] }));
    s.execute("layer.set", &json!({ "name": "Defpoints", "locked": true })).unwrap();
    let r = s.execute("erase", &json!({ "handles": [q.hex()] })).unwrap();
    assert_eq!((r["erased"].as_u64(), s.doc().unwrap().entity(q).is_some()), (Some(0), true), "Defpoints locked");
    s.execute("layer.set", &json!({ "name": "Defpoints", "locked": false })).unwrap();
    s.execute("layer.set", &json!({ "name": "0", "locked": true })).unwrap();
    let r = s.execute("erase", &json!({ "handles": [q.hex()] })).unwrap();
    assert_eq!((r["erased"].as_u64(), s.doc().unwrap().entity(q).is_some()), (Some(1), false), "layer 0 locked");
}

/// Through a real layout viewport the view being edited, the shown selection and a pick follow
/// the same rule: a point on Defpoints stays shown and selected where the viewport freezes
/// Defpoints, and is left out where it freezes layer 0, while a line on Defpoints goes the other
/// way.
#[test]
fn the_shown_selection_follows_the_layer_the_point_is_shown_by() {
    let mut s = Session::new();
    let l = on_defpoints(&mut s, "line", json!({ "points": [[40, -25], [50, -25]] }));
    let q = on_defpoints(&mut s, "point", json!({ "at": [20, -25] }));
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let v = s.execute("mview", &json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let (a, b) = (v["viewports"][0].as_str().unwrap().to_string(), v["viewports"][1].as_str().unwrap().to_string());
    s.execute("vplayer", &json!({ "handles": [a], "freeze": ["Defpoints"] })).unwrap();
    s.execute("vplayer", &json!({ "handles": [b], "freeze": ["0"] })).unwrap();
    // Each viewport with the object it shows, the one it leaves out and a point on the first.
    for (viewport, shown, hidden, p) in [(&a, q, l, [20.0, -25.0]), (&b, l, q, [45.0, -25.0])] {
        s.execute("mspace", &json!({ "handle": viewport })).unwrap();
        s.state_mut().unwrap().selection = vec![l, q];
        let st = s.state().unwrap();
        let entity = |h: Handle| st.doc.entity(h).unwrap();
        assert!(st.shows(entity(shown)) && !st.shows(entity(hidden)), "what the viewport shows");
        assert_eq!(st.shown_selection(), [shown], "the shown selection");
        assert_eq!(select::pick_in(&st.doc, &st.edit_space(), st.viewport_frozen(), Vec2::new(p[0], p[1]), 0.2), Some(shown), "a pick");
        s.execute("pspace", &json!({})).unwrap();
    }
}
