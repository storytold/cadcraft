//! Two blocks whose names differ only in the case of their letters are both in a DWG, which finds a
//! block by its name without case: the second is saved under a free name, with all that refers to
//! it, and a note says so.

use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_doc::vp_layers::seen_through;
use cadcraft_doc::{
    ArrayKind, ArrayParams, Block, Circle, Common, DimStyle, Drawing, Entity, EntityKind, Handle, Insert, Layer, LayerState, Layout, Leader, Line,
    Linetype, MLeader, RawTag, RectArray, ReplacedItem, Space, Viewport,
};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_io::{SaveOptions, Version, dwg_notes};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn raw(code: i32, value: &str) -> RawTag {
    RawTag { code, value: value.into() }
}

fn line() -> EntityKind {
    EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })
}

fn circle() -> EntityKind {
    EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 5.0 })
}

fn insert(block: &str) -> EntityKind {
    EntityKind::Insert(Insert { block: block.into(), ..Insert::default() })
}

fn define(d: &mut Drawing, name: &str, contents: impl IntoIterator<Item = EntityKind>) {
    let mut block = Block::new(name);
    for kind in contents {
        block.entities.push(Entity::new(d.new_handle(), kind));
    }
    d.blocks.insert(name.into(), Arc::new(block));
}

/// `TAG` holds a line, `tag` a circle.
fn siblings() -> Drawing {
    let mut d = Drawing::new_metric();
    define(&mut d, "TAG", [line()]);
    define(&mut d, "tag", [circle()]);
    d
}

fn through_dwg(d: &Drawing, version: Version) -> TestResult<Drawing> {
    cadcraft_io::dwg_worker::allow_in_process();
    let dwg = cadcraft_io::write_with(d, "case.dwg", &SaveOptions { version: Some(version), binary: false })?;
    Ok(cadcraft_io::read(&dwg, "case.dwg")?)
}

/// What the block a reference to `name` draws holds first: a line, a circle, or neither.
fn drawn(d: &Drawing, name: &str) -> &'static str {
    match d.block(name).and_then(|b| b.entities.iter().next()).map(|e| &e.kind) {
        Some(EntityKind::Line(_)) => "line",
        Some(EntityKind::Circle(_)) => "circle",
        _ => "neither",
    }
}

/// What each block reference of `entities` draws, in order.
fn references<'a>(d: &Drawing, entities: impl Iterator<Item = &'a Arc<Entity>>) -> Vec<&'static str> {
    entities.filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(drawn(d, &i.block)) } else { None }).collect()
}

#[test]
fn a_dwg_keeps_both_blocks_and_what_each_reference_draws() -> TestResult {
    let mut d = siblings();
    // A name neither block has draws the first, as it does in the open drawing.
    let spelled = ["tag", "TAG", "Tag"];
    for name in spelled {
        d.add(&Space::Model, Common::default(), insert(name))?;
    }
    define(&mut d, "HOST", spelled.map(insert));
    let before = references(&d, d.model.iter());
    assert_eq!(before, ["circle", "line", "line"]);
    for version in [Version::R2000, Version::R2004, Version::R2007, Version::R2010, Version::R2013, Version::R2018] {
        let back = through_dwg(&d, version)?;
        assert_eq!(references(&back, back.model.iter()), before, "{version:?}");
        let host = back.block("HOST").ok_or("no HOST")?;
        assert_eq!(references(&back, host.entities.iter()), before, "in a block, {version:?}");
    }
    Ok(())
}

#[test]
fn what_else_names_the_second_block_follows_it() -> TestResult {
    let mut d = siblings();
    // The arrowhead new dimensions get, set beside the current style.
    d.header.set_str("DIMBLK1", "tag");
    d.dim_styles.push(DimStyle { name: "ARROWS".into(), arrow_block1: "tag".into(), arrow_block2: "TAG".into(), ..DimStyle::default() });
    let overrides = serde_json::json!({ "DIMLDRBLK": "tag" }).as_object().cloned().unwrap_or_default();
    let vertices = vec![Vec3::ZERO, Vec3::new(40.0, 40.0, 0.0)];
    let leader = Leader { vertices: vertices.clone(), arrow: true, spline: false, style: "ARROWS".into(), overrides };
    d.add(&Space::Model, Common::default(), EntityKind::Leader(leader))?;
    let block = Insert { block: "tag".into(), ..Insert::default() };
    let multileader = MLeader {
        leaders: vec![vertices],
        landing: Vec3::new(50.0, 40.0, 0.0),
        dogleg: 2.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 2.0,
        spline: false,
        block: Some(block),
        underline: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(multileader))?;
    let array = ArrayParams {
        source: "tag".into(),
        kind: ArrayKind::Rect(RectArray { cols: 3, rows: 1, col_spacing: 20.0, row_spacing: 0.0, axis_angle: 0.0, row_elevation: 0.0 }),
        levels: 1,
        level_spacing: 0.0,
        replaced: [(1, "TAG"), (2, "tag")].map(|(i, block)| ReplacedItem { i, j: 0, level: 0, block: block.into() }).into(),
        editing: None,
    };
    let items = array.item_entities(&mut d).ok_or("no items")?;
    define(&mut d, "*U9", items.into_iter().map(|e| e.kind));
    d.blocks.get_mut("*U9").map(Arc::make_mut).ok_or("no array")?.array = Some(array);
    d.add(&Space::Model, Common::default(), insert("*U9"))?;

    let back = through_dwg(&d, Version::R2018)?;
    assert_eq!(drawn(&back, &back.header.str("DIMBLK1", "")), "circle", "the current arrowhead");
    let style = back.dim_style("ARROWS").ok_or("no style")?;
    assert_eq!([&style.arrow_block1, &style.arrow_block2].map(|n| drawn(&back, n)), ["circle", "line"]);
    let named = back.model.iter().find_map(|e| match &e.kind {
        EntityKind::Leader(l) => l.overrides.values().find_map(|v| v.as_str()).map(|n| drawn(&back, n)),
        _ => None,
    });
    assert_eq!(named, Some("circle"), "the leader's own arrowhead");
    let content = back.model.iter().find_map(|e| if let EntityKind::MLeader(m) = &e.kind { m.block.as_ref() } else { None });
    assert_eq!(content.map(|b| drawn(&back, &b.block)), Some("circle"), "the multileader's block");
    let (items, array) = back.blocks.values().find_map(|b| Some((&b.entities, b.array.as_ref()?))).ok_or("no array came back")?;
    assert_eq!(references(&back, items.iter()), ["circle", "line", "circle"]);
    assert_eq!(drawn(&back, &array.source), "circle");
    assert_eq!(array.replaced.iter().map(|r| drawn(&back, &r.block)).collect::<Vec<_>>(), ["line", "circle"]);
    Ok(())
}

/// A reference to a block that is not there draws nothing, also after the save.
#[test]
fn the_new_name_is_not_one_a_reference_waits_for() -> TestResult {
    let mut d = siblings();
    d.add(&Space::Model, Common::default(), insert("TAG_2"))?;
    let back = through_dwg(&d, Version::R2018)?;
    assert!(back.block("tag_3").is_some(), "{:?}", back.blocks.keys());
    assert!(!["line", "circle"].iter().any(|k| references(&back, back.model.iter()).contains(k)));
    Ok(())
}

/// A standard arrowhead is known by its letters and digits: its second block keeps its kind.
#[test]
fn a_standard_arrowhead_is_still_the_same_arrowhead_under_its_new_name() -> TestResult {
    use cadcraft_render::Arrowhead;
    let mut d = Drawing::new_metric();
    // Two blocks of another program, `_DOT` first and `_Dot` second, and the same for `_ORIGIN`.
    for (upper, mixed) in [("_DOT", "_Dot"), ("_ORIGIN", "_Origin")] {
        define(&mut d, upper, [line()]);
        define(&mut d, mixed, [circle()]);
    }
    d.dim_styles.push(DimStyle { name: "ARROWS".into(), arrow_block: "_Dot".into(), leader_arrow_block: "_Origin".into(), ..DimStyle::default() });
    let overrides = serde_json::json!({ "DIMLDRBLK": "_Dot" }).as_object().cloned().unwrap_or_default();
    let vertices = vec![Vec3::ZERO, Vec3::new(40.0, 40.0, 0.0)];
    let leader = Leader { vertices, arrow: true, spline: false, style: "ARROWS".into(), overrides };
    d.add(&Space::Model, Common::default(), EntityKind::Leader(leader))?;
    for version in [Version::R2000, Version::R2018] {
        let back = through_dwg(&d, version)?;
        let style = back.dim_style("ARROWS").ok_or("no style")?;
        assert_eq!(Arrowhead::parse(&style.arrow_block), Arrowhead::Dot, "{version:?}: {:?}", style.arrow_block);
        assert_eq!(Arrowhead::parse(&style.leader_arrow_block), Arrowhead::Origin, "{version:?}: {:?}", style.leader_arrow_block);
        assert_eq!([&style.arrow_block, &style.leader_arrow_block].map(|n| drawn(&back, n)), ["circle", "circle"], "{version:?}");
        let named = back.model.iter().find_map(|e| match &e.kind {
            EntityKind::Leader(l) => l.overrides.values().find_map(|v| v.as_str()).map(str::to_string),
            _ => None,
        });
        let named = named.ok_or("no leader override")?;
        assert_eq!(Arrowhead::parse(&named), Arrowhead::Dot, "{version:?}: {named:?}");
        assert_eq!(drawn(&back, &named), "circle", "{version:?}");
    }
    Ok(())
}

/// The arrowheads of a style and of the header, and the blocks of an array, can name a block that is
/// not there too: the new name is none of those.
#[test]
fn the_new_name_is_not_one_a_style_a_header_or_an_array_waits_for() -> TestResult {
    let mut d = siblings();
    d.dim_styles.push(DimStyle { name: "ARROWS".into(), arrow_block: "tag_2".into(), ..DimStyle::default() });
    d.header.set_str("DIMBLK1", "tag_3");
    let array = ArrayParams {
        source: "tag_4".into(),
        kind: ArrayKind::Rect(RectArray { cols: 3, rows: 1, col_spacing: 20.0, row_spacing: 0.0, axis_angle: 0.0, row_elevation: 0.0 }),
        levels: 1,
        level_spacing: 0.0,
        replaced: vec![ReplacedItem { i: 1, j: 0, level: 0, block: "tag_5".into() }],
        editing: None,
    };
    define(&mut d, "*U9", []);
    d.blocks.get_mut("*U9").map(Arc::make_mut).ok_or("no array")?.array = Some(array);
    let back = through_dwg(&d, Version::R2018)?;
    assert_eq!(drawn(&back, "tag_6"), "circle", "{:?}", back.blocks.keys());
    let style = back.dim_style("ARROWS").ok_or("no style")?;
    assert_eq!(drawn(&back, &style.arrow_block), "neither");
    assert_eq!(drawn(&back, &back.header.str("DIMBLK1", "")), "neither");
    Ok(())
}

#[test]
fn the_new_name_is_free_and_noted() -> TestResult {
    let mut d = siblings();
    assert!(
        matches!(dwg_notes(&d, Version::R2018).as_slice(), [note] if note.contains("\"tag\" as \"tag_2\"")),
        "{:?}",
        dwg_notes(&d, Version::R2018)
    );
    define(&mut d, "Tag_2", []);
    // The block of a layout has this name.
    d.layouts.push(Layout { block_name: Some("TAG_3".into()), ..Layout::new("Sheet", 7) });
    // Letters outside ASCII have case too, and a name can have no room for a number.
    define(&mut d, "GRÖSSE", [line()]);
    define(&mut d, "grösse", [circle()]);
    let long = "ä".repeat(127);
    define(&mut d, &long.to_uppercase(), [line()]);
    define(&mut d, &long, [circle()]);
    // What is kept for the second one stays with it.
    let kept = |tag: &str| ForeignExtra { xdata: vec![raw(1001, "ACME"), raw(1000, tag)], ..ForeignExtra::default() };
    let foreign = Arc::make_mut(&mut d.foreign);
    foreign.records.insert(("BLOCK_RECORD".into(), "GRÖSSE".into()), kept("first"));
    foreign.records.insert(("BLOCK_RECORD".into(), "GRöSSE".into()), kept("second"));
    let count = d.blocks.len();
    let back = through_dwg(&d, Version::R2018)?;
    assert_eq!(back.blocks.len(), count, "{:?}", back.blocks.keys());
    assert_eq!(back.block("Tag_2").map(|b| b.entities.len()), Some(0), "the block that had the name keeps it");
    assert!(back.blocks.keys().all(|n| n.len() <= 255));
    assert_eq!(dwg_notes(&back, Version::R2018), Vec::<String>::new());
    let notes = dwg_notes(&d, Version::R2018).concat();
    let given: Vec<&str> = notes.split(" as \"").skip(1).filter_map(|n| n.split('"').next()).collect();
    assert!(given.len() == 3 && given.iter().all(|n| back.blocks.contains_key(*n)), "the note has the names of the file: {notes}");
    let kept_for = |block: &str| {
        let name = back.block(block).map(|b| b.name.to_ascii_uppercase()).unwrap_or_default();
        let extra = back.foreign.records.get(&("BLOCK_RECORD".to_string(), name));
        extra.and_then(|x| x.xdata.iter().find(|t| t.code == 1000)).map(|t| t.value.clone())
    };
    assert_eq!([kept_for("GRÖSSE"), kept_for("grösse_2")], [Some("first".into()), Some("second".into())]);
    Ok(())
}

/// Both names share the key of what is kept. What came with `tag` alone goes with it under its new
/// name; with no spelling noted it stays with `TAG`, which keeps the name.
#[test]
fn what_came_with_the_second_block_follows_it() -> TestResult {
    let key = |name: &str| ("BLOCK_RECORD".to_string(), name.to_string());
    for (came_with, has_it, has_none) in [(Some("tag"), "TAG_2", "TAG"), (Some("TAG"), "TAG", "TAG_2"), (None, "TAG", "TAG_2")] {
        let mut d = siblings();
        let foreign = Arc::make_mut(&mut d.foreign);
        foreign.records.insert(key("TAG"), ForeignExtra { xdata: vec![raw(1001, "ACME"), raw(1000, "note")], ..ForeignExtra::default() });
        foreign.record_spellings.extend(came_with.map(|name| (key("TAG"), name.to_string())));
        let back = through_dwg(&d, Version::R2018)?;
        assert_eq!([drawn(&back, "TAG"), drawn(&back, "tag_2")], ["line", "circle"]);
        let note = |name: &str| back.foreign.records.get(&key(name)).is_some_and(|x| x.xdata.contains(&raw(1000, "note")));
        assert_eq!([note(has_it), note(has_none)], [true, false], "{came_with:?}");
    }
    Ok(())
}

/// A DWG takes `ÄA`, `äA` and `äa` for one name, and the last two share the key of what is kept, as
/// that goes by ASCII case only. Both get a new name, and what came with one of them goes with it;
/// with no spelling noted it goes with the first of the two.
#[test]
fn what_came_with_one_of_two_renamed_blocks_follows_it() -> TestResult {
    let key = |name: &str| ("BLOCK_RECORD".to_string(), name.to_ascii_uppercase());
    let (first, second) = ("\u{e4}A_2", "\u{e4}a_3");
    for (came_with, has_it, has_none) in [(Some("\u{e4}a"), second, first), (Some("\u{e4}A"), first, second), (None, first, second)] {
        let mut d = Drawing::new_metric();
        define(&mut d, "\u{c4}A", []);
        define(&mut d, "\u{e4}A", [line()]);
        define(&mut d, "\u{e4}a", [circle()]);
        let foreign = Arc::make_mut(&mut d.foreign);
        foreign.records.insert(key("\u{e4}a"), ForeignExtra { xdata: vec![raw(1001, "ACME"), raw(1000, "note")], ..ForeignExtra::default() });
        foreign.record_spellings.extend(came_with.map(|name| (key(name), name.to_string())));
        let back = through_dwg(&d, Version::R2018)?;
        assert_eq!([drawn(&back, first), drawn(&back, second)], ["line", "circle"]);
        let note = |name: &str| back.foreign.records.get(&key(name)).is_some_and(|x| x.xdata.contains(&raw(1000, "note")));
        assert_eq!([note(has_it), note(has_none)], [true, false], "{came_with:?}");
    }
    Ok(())
}

/// The layers of an xref have its name before theirs, so the other block gets the new name.
#[test]
fn an_xref_keeps_its_name() {
    let mut d = siblings();
    d.blocks.get_mut("tag").map(Arc::make_mut).expect("tag").xref_path = Some("tag.dwg".into());
    assert!(
        matches!(dwg_notes(&d, Version::R2018).as_slice(), [note] if note.contains("\"TAG\" as \"TAG_2\"")),
        "{:?}",
        dwg_notes(&d, Version::R2018)
    );
}

fn viewport(frozen_layers: Vec<String>) -> Viewport {
    Viewport {
        center: Vec3::new(50.0, 40.0, 0.0),
        width: 80.0,
        height: 60.0,
        view_center: Vec2::new(10.0, 10.0),
        view_height: 50.0,
        id: 2,
        frozen_layers,
        ..Viewport::default()
    }
}

/// An xref `name` of the file `path`.
fn attach(d: &mut Drawing, name: &str, path: &str) {
    d.blocks.insert(name.into(), Arc::new(Block { xref_path: Some(path.into()), ..Block::new(name) }));
}

/// Keep for `layer` that `viewport` shows it in red, as AutoCAD does: a record in the layer's
/// extension dictionary.
fn red_in(d: &mut Drawing, layer: &str, viewport: Handle) {
    let [dictionary, record, owner] = std::array::from_fn(|_| d.new_handle());
    let kept = Arc::make_mut(&mut d.foreign);
    let role = ("LAYER".to_string(), layer.to_ascii_uppercase());
    kept.records.insert(role.clone(), ForeignExtra { xdict: Some(dictionary), ..ForeignExtra::default() });
    kept.targets.insert(owner, role);
    let mut tags = vec![raw(5, &dictionary.hex()), raw(330, &owner.hex()), raw(100, "AcDbDictionary"), raw(280, "1"), raw(281, "1")];
    tags.extend([raw(3, "ADSK_XREC_LAYER_COLOR_OVR"), raw(360, &record.hex())]);
    kept.objects.push(ForeignObject { handle: dictionary, kind: "DICTIONARY".into(), tags });
    let mut tags = vec![raw(5, &record.hex()), raw(330, &dictionary.hex()), raw(100, "AcDbXrecord"), raw(280, "1")];
    tags.extend([raw(102, "{ADSK_LYR_COLOR_OVERRIDE"), raw(335, &viewport.hex()), raw(420, "-1023410175"), raw(102, "}")]);
    kept.objects.push(ForeignObject { handle: record, kind: "XRECORD".into(), tags });
}

/// Two such xrefs have one set of layers in the drawing; in the DWG each has the host's settings,
/// also those of a viewport and of a layer state.
#[test]
fn an_xref_under_a_new_name_keeps_the_settings_of_its_layers() -> TestResult {
    let mut d = Drawing::new_metric();
    attach(&mut d, "SITE", "a/site.dwg");
    attach(&mut d, "site", "b/site.dwg");
    d.linetypes.push(Linetype { name: "SITE|DASHES".into(), ..Linetype::continuous() });
    d.layers.push(Layer { name: "SITE|WALLS".into(), color: Color::Index(3), linetype: "SITE|DASHES".into(), frozen: true, ..Layer::default() });
    let on = Layer { name: "SITE|WALLS".into(), color: Color::Index(4), ..Layer::default() };
    d.layer_states.push(LayerState::new("Walls", vec![on], "0"));
    let sheet = Space::Paper(d.layouts[0].name.clone());
    let sees = d.add(&sheet, Common::default(), EntityKind::Viewport(viewport(vec!["SITE|WALLS".into()])))?;
    red_in(&mut d, "SITE|WALLS", sees);
    let next = d.clone().new_handle();
    let back = through_dwg(&d, Version::R2018)?;
    assert_eq!(d.new_handle().0, next.0 + 1, "the save gave out handles of the open drawing");
    let viewports = back.layouts[0].entities.iter().filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some((e.handle, v)) } else { None });
    let (sees, frozen) = viewports.map(|(h, v)| (h, v.frozen_layers.clone())).find(|(_, f)| !f.is_empty()).ok_or("no viewport")?;
    assert_eq!(frozen, ["SITE|WALLS", "site_2|WALLS"]);
    let seen = seen_through(&back, sees).ok_or("the viewport sets nothing")?;
    for (name, path) in [("SITE", "a/site.dwg"), ("site_2", "b/site.dwg")] {
        assert_eq!(back.block(name).and_then(|b| b.xref_path.as_deref()), Some(path));
        let walls = format!("{name}|WALLS");
        let layer = back.layer(&walls).ok_or("no layer")?;
        assert_eq!((layer.color, layer.frozen), (Color::Index(3), true), "{name}");
        assert_eq!(layer.linetype, format!("{name}|DASHES"));
        assert_eq!(seen.layer(&walls).map(|l| l.color), Some(Color::Index(1)), "{name} in the viewport");
        let state = back.layer_states.first().ok_or("no layer state")?;
        assert_eq!(state.layers.iter().find(|l| l.name == walls).map(|l| l.color), Some(Color::Index(4)), "{name} in the layer state");
    }
    Ok(())
}

/// The drawing tells `É` from `é`, so each such xref has layers of its own, and takes them along
/// to a new name. That name is not one whose layers are there from an earlier xref.
#[test]
fn an_xref_takes_the_layers_of_its_own_to_its_new_name() -> TestResult {
    let mut d = Drawing::new_metric();
    attach(&mut d, "É", "a/e.dwg");
    attach(&mut d, "é", "b/e.dwg");
    let layers = [("É|WALLS", 3), ("é|WALLS", 2), ("é_2|WALLS", 5)];
    d.layers.extend(layers.map(|(name, color)| Layer { name: name.into(), color: Color::Index(color), ..Layer::default() }));
    d.linetypes.push(Linetype { name: "é|DASHES".into(), ..Linetype::continuous() });
    // The host uses them too.
    d.layers.push(Layer { name: "HOST".into(), linetype: "é|DASHES".into(), ..Layer::default() });
    d.header.set_str("CLAYER", "é|WALLS");
    d.layer_states.push(LayerState::new("Walls", vec![Layer { name: "é|WALLS".into(), ..Layer::default() }], "é|WALLS"));
    let overrides = serde_json::json!({ "DIMLTYPE": "é|DASHES" }).as_object().cloned().unwrap_or_default();
    let vertices = vec![Vec3::ZERO, Vec3::new(40.0, 40.0, 0.0)];
    let leader = Leader { vertices, arrow: true, spline: false, style: "Standard".into(), overrides };
    d.add(&Space::Model, Common { layer: "é|WALLS".into(), linetype: "é|DASHES".into(), ..Common::default() }, line())?;
    d.add(&Space::Model, Common::default(), EntityKind::Leader(leader))?;
    let sheet = Space::Paper(d.layouts[0].name.clone());
    let sees = d.add(&sheet, Common::default(), EntityKind::Viewport(viewport(vec!["é|WALLS".into()])))?;
    red_in(&mut d, "é|WALLS", sees);
    let back = through_dwg(&d, Version::R2018)?;
    assert_eq!(back.block("é_3").and_then(|b| b.xref_path.as_deref()), Some("b/e.dwg"));
    let on = &back.model.iter().next().ok_or("no line")?.common;
    assert_eq!((on.layer.as_str(), on.linetype.as_str()), ("é_3|WALLS", "é_3|DASHES"));
    assert_eq!(back.layer("HOST").map(|l| l.linetype.as_str()), Some("é_3|DASHES"));
    assert_eq!(back.header.str("CLAYER", "0"), "é_3|WALLS");
    assert_eq!(back.layer_states.first().map(|s| s.current.as_str()), Some("é_3|WALLS"));
    let given =
        back.model.iter().find_map(|e| if let EntityKind::Leader(l) = &e.kind { l.overrides.values().find_map(|v| v.as_str()) } else { None });
    assert_eq!(given, Some("é_3|DASHES"), "the leader's own linetype");
    let mut walls: Vec<_> = back.layers.iter().filter(|l| l.name.ends_with("|WALLS")).map(|l| (l.name.as_str(), l.color)).collect();
    walls.sort_by_key(|(name, _)| *name);
    assert_eq!(walls, [("É|WALLS", Color::Index(3)), ("é_2|WALLS", Color::Index(5)), ("é_3|WALLS", Color::Index(2))]);
    let viewports = back.layouts[0].entities.iter().filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some((e.handle, v)) } else { None });
    let (sees, frozen) = viewports.map(|(h, v)| (h, v.frozen_layers.clone())).find(|(_, f)| !f.is_empty()).ok_or("no viewport")?;
    assert_eq!(frozen, ["é_3|WALLS"]);
    let seen = seen_through(&back, sees).ok_or("the viewport sets nothing")?;
    let colors = ["É|WALLS", "é_3|WALLS"].map(|name| seen.layer(name).map(|l| l.color));
    assert_eq!(colors, [Some(Color::Index(3)), Some(Color::Index(1))]);
    Ok(())
}

/// Data kept under a name two blocks share goes with one of them in the file, so the note counts
/// its shortened text once.
#[test]
fn a_shortened_text_of_a_shared_name_is_noted_once() {
    let mut d = siblings();
    let long = ForeignExtra { xdata: vec![raw(1001, "ACME"), raw(1000, &"x".repeat(300))], ..ForeignExtra::default() };
    Arc::make_mut(&mut d.foreign).records.insert(("BLOCK_RECORD".into(), "TAG".into()), long);
    let notes = dwg_notes(&d, Version::R2004);
    let cut: Vec<_> = notes.iter().filter(|n| n.contains("shortened")).collect();
    assert!(matches!(cut.as_slice(), [note] if note.matches("BLOCK_RECORD").count() == 1), "{notes:?}");
}
