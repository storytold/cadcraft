//! XREF Bind and layout viewports (#4664): a viewport's freeze and colour override of an xref's
//! layer follow the layer to the name it is bound as.

use std::path::Path;
use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::color::Color;
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Block, Drawing, Entity, EntityKind, Handle, Insert, Layer, Line, Viewport};
use serde_json::{Value, json};

use crate::refedit_xref::hooks;
use crate::temp_dir::TempDir;

fn save(d: &Drawing, path: &Path) {
    std::fs::write(path, cadcraft_io::write(d, path).unwrap()).unwrap();
}

/// A red line on a layer of its own, so the layer is in use.
fn layer_with_line(d: &mut Drawing, name: &str, y: f64) {
    d.layers.push(Layer { name: name.into(), color: Color::Index(1), ..Layer::default() });
    let h = d.new_handle();
    let mut e = Entity::new(h, EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) }));
    e.common.layer = name.into();
    d.model.push(e);
}

/// A new drawing with `xref` attached from `file` and referenced once.
fn attach(d: &mut Drawing, xref: &str, file: &str) {
    let mut b = Block::new(xref);
    b.xref_path = Some(file.into());
    d.blocks.insert(xref.into(), Arc::new(b));
    let h = d.new_handle();
    d.model.push(Entity::new(
        h,
        EntityKind::Insert(Insert {
            block: xref.into(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
    ));
}

/// A session on a host drawing with `site` attached, which has layers Hidden and Paint, those of
/// `extra`, and attaches `deep`, with layer Deep. The host has `own` layers of its own, and layouts A
/// and B with three viewports between them.
fn host(dir: &TempDir, own: &[&str], extra: &[&str]) -> (Session, Vec<String>) {
    hooks();
    let mut deep = Drawing::new_metric();
    layer_with_line(&mut deep, "Deep", 2.0);
    save(&deep, &dir.join("deep.dxf"));
    let mut site = Drawing::new_metric();
    layer_with_line(&mut site, "Hidden", 0.0);
    layer_with_line(&mut site, "Paint", 1.0);
    for (i, name) in extra.iter().enumerate() {
        layer_with_line(&mut site, name, 3.0 + i as f64);
    }
    attach(&mut site, "deep", "deep.dxf");
    save(&site, &dir.join("site.dxf"));
    let mut d = Drawing::new_metric();
    for (i, name) in own.iter().enumerate() {
        layer_with_line(&mut d, name, 5.0 + i as f64);
    }
    save(&d, &dir.join("host.dxf"));
    let mut s = Session::new();
    s.execute("open", &json!({ "path": dir.path_str("host.dxf") })).unwrap();
    s.execute("xattach", &json!({ "path": "site.dxf" })).unwrap();
    for name in ["A", "B"] {
        s.execute("layout.new", &json!({ "name": name })).unwrap();
    }
    s.execute("mview", &json!({ "layout": "B", "p1": [10, 10], "p2": [60, 60] })).unwrap();
    let views: Vec<String> = viewports(s.doc().unwrap()).map(|(h, _)| h).collect();
    assert_eq!(views.len(), 3);
    (s, views)
}

/// The viewports of layouts A and B, in order.
fn viewports(d: &Drawing) -> impl Iterator<Item = (String, &Viewport)> {
    d.layouts.iter().filter(|l| l.name == "A" || l.name == "B").flat_map(|l| l.entities.iter()).filter_map(|e| match &e.kind {
        EntityKind::Viewport(v) if !v.is_sheet() => Some((e.handle.hex(), v)),
        _ => None,
    })
}

fn vplayer(s: &mut Session, view: &str, params: Value) {
    let mut p = params;
    p["handle"] = json!(view);
    s.execute("vplayer", &p).unwrap();
}

/// How the note about layers that viewports show as before starts.
const NOTE: &str = "Layers bound into an existing layer:";

type Settings = (Vec<String>, Vec<(String, Color)>);

/// What each of those viewports freezes and recolours, by upper-cased layer name, sorted. By
/// position: a saved drawing may number its objects anew.
fn settings(d: &Drawing) -> Vec<Settings> {
    viewports(d)
        .map(|(_, v)| {
            let mut frozen: Vec<String> = v.frozen_layers.iter().map(|l| l.to_ascii_uppercase()).collect();
            frozen.sort();
            let mut colors: Vec<(String, Color)> = v.layer_colors.iter().map(|(l, c)| (l.to_ascii_uppercase(), *c)).collect();
            colors.sort_by(|a, b| a.0.cmp(&b.0));
            (frozen, colors)
        })
        .collect()
}

fn upper(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_ascii_uppercase()).collect()
}

#[test]
fn bind_moves_viewport_freezes_and_colors_to_the_bound_names() {
    for insert in [false, true] {
        let dir = TempDir::new("bind-viewport");
        let (mut s, views) = host(&dir, &[], &[]);
        vplayer(&mut s, &views[0], json!({ "freeze": ["site|Hidden", "site|deep|Deep"] }));
        vplayer(&mut s, &views[1], json!({ "colors": { "site|Paint": "green" } }));
        vplayer(&mut s, &views[2], json!({ "freeze": ["site|Paint"], "colors": { "site|deep|Deep": 5 } }));
        let before = settings(s.doc().unwrap());

        s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": insert })).unwrap();
        let (hidden, paint, deep) = if insert { ("Hidden", "Paint", "deep$0$Deep") } else { ("site$0$Hidden", "site$0$Paint", "site$0$deep$0$Deep") };
        let green = Color::parse("green").unwrap();
        let check = |d: &Drawing, how: &str| {
            for name in [hidden, paint, deep] {
                assert!(d.layer(name).is_some(), "{how}: no layer {name}");
            }
            let mut frozen = upper(&[deep, hidden]);
            frozen.sort();
            let expected = vec![
                (frozen, vec![]),
                (vec![], vec![(paint.to_ascii_uppercase(), green)]),
                (upper(&[paint]), vec![(deep.to_ascii_uppercase(), Color::Index(5))]),
            ];
            assert_eq!(settings(d), expected, "{how}");
        };
        check(s.doc().unwrap(), "bound");
        for name in ["b.dxf", "b.dwg"] {
            cadcraft_io::dwg_worker::allow_in_process();
            let bytes = cadcraft_io::write(s.doc().unwrap(), name).unwrap();
            check(&cadcraft_io::read(&bytes, name).unwrap(), name);
        }

        s.execute("undo", &json!({})).unwrap();
        assert_eq!(settings(s.doc().unwrap()), before, "one Undo takes the whole Bind back");
    }
}

#[test]
fn insert_bind_leaves_the_viewports_of_the_drawings_own_layers_and_says_so() {
    let dir = TempDir::new("bind-viewport-own");
    let (mut s, views) = host(&dir, &["Hidden", "Paint"], &[]);
    vplayer(&mut s, &views[0], json!({ "freeze": ["site|Hidden"], "colors": { "site|Paint": "green" } }));
    // Both already frozen: binding changes nothing this viewport shows.
    vplayer(&mut s, &views[1], json!({ "freeze": ["Hidden", "site|Hidden"] }));
    vplayer(&mut s, &views[2], json!({ "freeze": ["Paint"] }));

    s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": true })).unwrap();
    // The first viewport's freeze and color were the xref's alone: the drawing's own objects stay
    // as they were.
    let expected = vec![(vec![], vec![]), (upper(&["Hidden"]), vec![]), (upper(&["Paint"]), vec![])];
    assert_eq!(settings(s.doc().unwrap()), expected);
    let said: Vec<&String> = s.log.iter().filter(|l| l.starts_with(NOTE)).collect();
    assert_eq!(said.len(), 1, "{:?}", s.log);
    assert!(said[0].contains("\"Hidden\"") && said[0].contains("\"Paint\""), "{said:?}");
}

#[test]
fn a_bind_that_changes_nothing_a_viewport_shows_says_nothing_about_it() {
    let dir = TempDir::new("bind-viewport-quiet");
    let (mut s, views) = host(&dir, &["Hidden"], &[]);
    vplayer(&mut s, &views[0], json!({ "freeze": ["Hidden", "site|Hidden"] }));
    let r = s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": true })).unwrap();
    assert!(r.get("notes").is_none(), "{r}");
    assert!(!s.log.iter().any(|l| l.starts_with(NOTE)), "{:?}", s.log);
    assert_eq!(settings(s.doc().unwrap())[0], (upper(&["Hidden"]), vec![]));
}

#[test]
fn a_setting_of_the_drawings_own_layer_alone_is_named_too() {
    // The xref's objects go into that layer, so the viewport now shows them differently.
    for change in [json!({ "freeze": ["Hidden"] }), json!({ "colors": { "Hidden": "green" } })] {
        let dir = TempDir::new("bind-viewport-one-side");
        let (mut s, views) = host(&dir, &["Hidden"], &[]);
        vplayer(&mut s, &views[0], change.clone());
        let before = settings(s.doc().unwrap());
        let r = s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": true })).unwrap();
        assert!(r["notes"][0].as_str().is_some_and(|m| m.contains("\"Hidden\"")), "{change}: {r}");
        // The app echoes a `message` itself, so the note would show twice there.
        assert!(r.get("message").is_none(), "{change}: {r}");
        assert_eq!(settings(s.doc().unwrap()), before, "{change}");
    }
}

#[test]
fn layers_of_the_xref_that_become_one_are_compared_with_each_other() {
    // An XBIND in the xref's file left a layer `deep$0$Deep` there: Insert gives it and `deep`'s own
    // Deep the same name.
    let both = ["site|deep$0$Deep", "site|deep|Deep"];
    for (freeze, differ) in [(&both[..1], true), (&both[1..], true), (&both[..], false)] {
        let dir = TempDir::new("bind-viewport-two-to-one");
        let (mut s, views) = host(&dir, &[], &["deep$0$Deep"]);
        vplayer(&mut s, &views[0], json!({ "freeze": freeze }));
        let r = s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": true })).unwrap();
        let named = r["notes"].as_array().is_some_and(|n| n.iter().any(|m| m.as_str().is_some_and(|m| m.contains("\"deep$0$Deep\""))));
        assert_eq!(named, differ, "{freeze:?}: {r}");
        // The drawing had no such layer before.
        assert!(!r["notes"].to_string().contains(NOTE), "{freeze:?}: {r}");
        if differ {
            assert!(r["notes"][0].as_str().is_some_and(|m| m.contains(both[0])), "{freeze:?}: {r}");
        }
        // The first of the two in storage keeps its setting.
        let kept = if freeze.contains(&both[0]) { upper(&["deep$0$Deep"]) } else { Vec::new() };
        assert_eq!(settings(s.doc().unwrap())[0].0, kept, "{freeze:?}");
    }
}

#[test]
fn each_merged_target_names_the_layer_whose_viewport_settings_stay() {
    let dir = TempDir::new("bind-viewport-targets");
    let (mut s, views) = host(&dir, &[], &[]);
    // The XBIND copies follow the nested layers in storage, but sort before them by name.
    let d = s.doc_mut().unwrap();
    d.ensure_layer("site|deep|Other");
    d.ensure_layer("site|deep$0$DEEP");
    d.ensure_layer("site|deep$0$Other");
    vplayer(&mut s, &views[0], json!({ "freeze": ["site|deep|Deep", "site|deep$0$Other"] }));
    let r = s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": true })).unwrap();
    let notes = r["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 2, "{r}");
    for name in ["Deep", "Other"] {
        let target = format!("\"deep$0${name}\"");
        let source = format!("\"site|deep|{name}\"");
        assert!(notes.iter().any(|m| m.as_str().is_some_and(|m| m.contains(&target) && m.contains(&source))), "{r}");
    }
    assert_eq!(settings(s.doc().unwrap())[0].0, upper(&["deep$0$Deep"]));
}

#[test]
fn a_layer_from_an_earlier_xref_in_the_same_bind_is_named_once() {
    let dir = TempDir::new("bind-viewport-several");
    let (mut s, views) = host(&dir, &[], &[]);
    for file in ["second.dxf", "third.dxf"] {
        let mut other = Drawing::new_metric();
        layer_with_line(&mut other, "HIDDEN", 1.0);
        save(&other, &dir.join(file));
        s.execute("xattach", &json!({ "path": file })).unwrap();
    }
    vplayer(&mut s, &views[0], json!({ "freeze": ["site|Hidden"] }));
    let r = s.execute("-xref", &json!({ "option": "bind", "names": ["site", "second", "third"], "exact": true, "insert": true })).unwrap();
    let notes = r["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{r}");
    assert!(notes[0].as_str().is_some_and(|m| m.contains("\"Hidden\"") && m.contains("\"site|Hidden\"")), "{r}");
    assert_eq!(settings(s.doc().unwrap())[0].0, upper(&["Hidden"]));
}

#[test]
fn bind_drops_a_viewport_entry_left_under_a_name_it_takes() {
    // Entries for names no layer has yet, as `viewport.set` and another file can leave them.
    let dir = TempDir::new("bind-viewport-left-over");
    let (mut s, views) = host(&dir, &[], &[]);
    vplayer(&mut s, &views[0], json!({ "freeze": ["site$0$Hidden"], "colors": { "site$0$Paint": "red" } }));
    vplayer(&mut s, &views[0], json!({ "colors": { "site|Paint": "green" } }));
    vplayer(&mut s, &views[1], json!({ "freeze": ["site$0$Hidden"], "colors": { "site$0$Paint": "red" } }));
    s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": false })).unwrap();
    let green = Color::parse("green").unwrap();
    let expected = vec![(vec![], vec![("SITE$0$PAINT".to_string(), green)]), (vec![], vec![]), (vec![], vec![])];
    assert_eq!(settings(s.doc().unwrap()), expected);
}

#[test]
fn a_repeated_viewport_color_is_compared_as_it_is_drawn() {
    // A file can list one layer twice; the first entry is the one drawn.
    let dir = TempDir::new("bind-viewport-repeated");
    let (mut s, views) = host(&dir, &["Paint"], &[]);
    let (green, blue) = (Color::parse("green").unwrap(), Color::parse("blue").unwrap());
    let h = Handle::parse_hex(&views[0]).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Viewport(v) = &mut e.kind {
                v.layer_colors = vec![("Paint".into(), green), ("PAINT".into(), blue), ("site|Paint".into(), blue)];
            }
        })
        .unwrap();
    let r = s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": true })).unwrap();
    assert!(r["notes"][0].as_str().is_some_and(|m| m.contains("\"Paint\"")), "{r}");
}

#[test]
fn a_layer_that_two_spellings_go_into_is_named_once_as_the_drawing_has_it() {
    let dir = TempDir::new("bind-viewport-spelling");
    let (mut s, views) = host(&dir, &["deep$0$Deep"], &["DEEP$0$DEEP"]);
    vplayer(&mut s, &views[0], json!({ "freeze": ["deep$0$Deep"] }));
    let r = s.execute("-xref", &json!({ "option": "bind", "names": "site", "insert": true })).unwrap();
    let note = r["notes"][0].as_str().unwrap_or_default();
    assert!(note.contains("\"deep$0$Deep\""), "{r}");
    assert_eq!(note.to_ascii_lowercase().matches("\"deep$0$deep\"").count(), 1, "{r}");
}
