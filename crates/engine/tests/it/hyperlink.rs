//! HYPERLINK, and the `hyperlink` of `properties.set`: links of objects set, changed, listed and
//! taken away, from JSON and at the command line, and kept in a saved drawing. HYPERLINK.OPEN:
//! where a link leads, and what is refused.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::{LinkTarget, link_target};
use cadcraft_engine::doc::{Handle, Hyperlink};
use serde_json::{Value, json};

/// A drawing with `n` lines, the second and later ones without a link.
fn lines(n: usize) -> (Session, Vec<String>) {
    let mut s = Session::new();
    let hs = (0..n).map(|i| s.execute("line", &json!({ "points": [[0, i], [9, i]] })).unwrap()["handles"][0].as_str().unwrap().to_string()).collect();
    (s, hs)
}

fn link(s: &Session, h: &str) -> Option<Hyperlink> {
    s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().common.hyperlink()
}

fn to(url: &str, description: &str, location: &str) -> Option<Hyperlink> {
    Some(Hyperlink { url: url.into(), description: description.into(), location: location.into() })
}

fn set(s: &mut Session, p: Value) -> Value {
    s.execute("hyperlink", &p).unwrap()
}

/// Types the lines at the command line.
fn typed(s: &mut Session, lines: &[&str]) {
    for l in lines {
        s.cmdline(l).unwrap();
    }
}

#[test]
fn what_is_not_given_stays() {
    let (mut s, h) = lines(2);
    let both = json!([h[0], h[1]]);
    set(&mut s, json!({ "handles": both, "url": " https://example.com/a ", "description": "A door", "location": "p2" }));
    assert_eq!(link(&s, &h[1]), to("https://example.com/a", "A door", "p2"));
    set(&mut s, json!({ "handles": [h[0]], "url": "https://example.com/b" }));
    assert_eq!(link(&s, &h[0]), to("https://example.com/b", "A door", "p2"));
    set(&mut s, json!({ "handles": [h[0]], "description": null, "location": "" }));
    assert_eq!(link(&s, &h[0]), to("https://example.com/b", "", ""));
    // To a place in this drawing and back: the place was no place on the page.
    set(&mut s, json!({ "handles": [h[0]], "url": "#Layout1", "location": "" }));
    assert_eq!(link(&s, &h[0]), to("", "", "Layout1"));
    set(&mut s, json!({ "handles": [h[0]], "url": "https://example.com/c" }));
    assert_eq!(link(&s, &h[0]), to("https://example.com/c", "", ""));
    // Listed, then taken away from all of them.
    let r = set(&mut s, json!({ "handles": both }));
    assert_eq!((r["count"].as_u64(), r["links"][1]["location"].as_str()), (Some(2), Some("p2")));
    assert_eq!(set(&mut s, json!({ "handles": both, "remove": true }))["changed"], 2);
    assert_eq!((link(&s, &h[0]), link(&s, &h[1])), (None, None));
    s.undo().unwrap();
    assert!(link(&s, &h[0]).is_some() && link(&s, &h[1]).is_some(), "one undo step");
}

/// The link and other extended data share one limit: a link taken away makes room in the same call,
/// and one that is added counts.
#[test]
fn a_link_and_other_data_are_counted_together() {
    let (mut s, h) = lines(1);
    let groups = |s: &Session| s.doc().unwrap().entity(Handle::parse_hex(&h[0]).unwrap()).unwrap().common.xdata.len();
    let url = "https://example.com/a";
    set(&mut s, json!({ "handles": h, "url": url }));
    let room = cadcraft_engine::doc::MAX_XDATA_GROUPS - groups(&s);
    let fill: Vec<Value> = (1..room).map(|_| json!([1000, "x"])).collect();
    let mut change = |p: Value| {
        let mut p = p;
        p["handles"] = json!(h);
        s.execute("properties.set", &p).map(|_| groups(&s))
    };
    let full = change(json!({ "xdata": { "FILL": fill } })).unwrap();
    assert_eq!(full, cadcraft_engine::doc::MAX_XDATA_GROUPS);
    let more = json!({ "MORE": [[1000, "x"]] });
    assert!(change(json!({ "xdata": more })).is_err());
    assert!(change(json!({ "xdata": more, "hyperlink": "" })).unwrap() <= full);
    assert!(change(json!({ "xdata": { "LAST": [[1000, "x"]] }, "hyperlink": url })).is_err());
}

/// The answers are for the objects of the space they were chosen in: when a script shows another
/// one meanwhile, the command ends.
#[test]
fn another_space_shown_meanwhile_ends_the_prompts() {
    for selected_first in [true, false] {
        let (mut s, h) = lines(1);
        if selected_first {
            s.execute("select", &json!({ "handles": h })).unwrap();
        }
        s.start("hyperlink").unwrap();
        if !selected_first {
            s.cmdline("all").unwrap();
            // Enter ends the selection.
            s.cmdline("").unwrap();
        }
        assert!(s.prompt_text().contains("ddress"), "{}", s.prompt_text());
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let _ = s.cmdline("https://example.com");
        assert!(s.running.is_none(), "{selected_first}");
        assert_eq!(link(&s, &h[0]), None, "{selected_first}");
    }
}

/// A call that changes nothing, one that only asks and a refused one leave no undo step.
#[test]
fn nothing_changed_is_no_undo_step() {
    let (mut s, h) = lines(2);
    set(&mut s, json!({ "handles": [h[0]], "url": "https://example.com" }));
    let r = set(&mut s, json!({ "handles": [h[0], h[1]], "description": null }));
    assert_eq!((r["changed"].as_u64(), r["ignored"].as_u64()), (Some(0), Some(2)));
    set(&mut s, json!({ "handles": [h[1]], "description": "No address to go with" }));
    assert_eq!(link(&s, &h[1]), None);
    // Nothing selected: every link of the space.
    s.execute("select", &json!({ "handles": [] })).unwrap();
    assert_eq!(set(&mut s, json!({}))["links"][0]["handle"], json!(h[0]));
    let long = "x".repeat(256);
    for bad in [
        json!({ "url": 5 }),
        json!({ "url": "a\nb" }),
        json!({ "url": "\n" }),
        json!({ "url": "#Layout1\n" }),
        json!({ "description": "\tDoor" }),
        json!({ "location": "p2\r" }),
        json!({ "url": long }),
        json!({ "url": "#" }),
        json!({ "url": "#Layout1", "location": "Layout2" }),
        json!({ "remove": true, "url": "https://example.com" }),
        json!({ "remove": 1 }),
    ] {
        let mut p = bad.clone();
        p["handles"] = json!([h[0], h[1]]);
        assert!(s.execute("hyperlink", &p).is_err(), "{bad}");
    }
    assert!(s.execute("properties.set", &json!({ "handles": [h[0]], "hyperlink": "\n" })).is_err());
    assert!(s.execute("hyperlink", &json!({ "url": "https://example.com" })).is_err(), "no objects");
    assert!(s.execute("properties.set", &json!({ "handles": [h[1]], "color": 1, "hyperlink": { "href": "x" } })).is_err());
    s.undo().unwrap();
    assert_eq!(link(&s, &h[0]), None, "the one step is the link set first");
}

/// The Properties palette's call with the link an object has already is no undo step either, and
/// keeps what can be redone; one with another key beside it is a step as before.
#[test]
fn the_same_link_again_keeps_redo() {
    let (mut s, h) = lines(1);
    let url = "https://example.com";
    set(&mut s, json!({ "handles": h, "url": url }));
    set(&mut s, json!({ "handles": h, "description": "A door" }));
    s.undo().unwrap();
    for same in [json!(url), json!({ "url": url }), json!({})] {
        let r = s.execute("properties.set", &json!({ "handles": h, "hyperlink": same })).unwrap();
        assert_eq!(r["ignored"], json!([]), "{same}");
    }
    s.redo().unwrap();
    assert_eq!(link(&s, &h[0]), to(url, "A door", ""));
    s.execute("properties.set", &json!({ "handles": h, "hyperlink": url, "color": 1 })).unwrap();
    s.undo().unwrap();
    assert_eq!(link(&s, &h[0]), to(url, "A door", ""), "the step undone is the colour");
}

#[test]
fn objects_on_locked_layers_keep_their_links() {
    let (mut s, h) = lines(2);
    s.doc_mut().unwrap().ensure_layer("L");
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    s.doc_mut().unwrap().modify_entity(Handle::parse_hex(&h[1]).unwrap(), |e| e.common.layer = "L".into()).unwrap();
    let r = set(&mut s, json!({ "handles": [h[0], h[1]], "url": "https://example.com" }));
    assert_eq!((r["changed"].as_u64(), r["locked"].as_u64()), (Some(1), Some(1)));
    assert!(link(&s, &h[0]).is_some() && link(&s, &h[1]).is_none());
}

#[test]
fn the_command_line_asks_and_enter_keeps() {
    let (mut s, h) = lines(2);
    let first = |s: &mut Session, lines: &[&str]| {
        s.execute("select", &json!({ "handles": [h[0]] })).unwrap();
        typed(s, &["HYPERLINK"]);
        typed(s, lines);
    };
    // Nothing is there to keep: Enter ends the command.
    first(&mut s, &[""]);
    assert!(s.running.is_none() && link(&s, &h[0]).is_none());
    // Spaces are a part of the answer.
    first(&mut s, &["https://example.com/a b", "", "The north door"]);
    assert_eq!(link(&s, &h[0]), to("https://example.com/a b", "The north door", ""));
    // A bad answer is asked again.
    first(&mut s, &["#"]);
    assert!(s.running.is_some());
    typed(&mut s, &["", "p3", "."]);
    assert_eq!(link(&s, &h[0]), to("https://example.com/a b", "", "p3"));
    // A place in this drawing has no place of its own to ask for.
    first(&mut s, &["#Layout1", "Sheet"]);
    assert!(s.running.is_none());
    assert_eq!(link(&s, &h[0]), to("", "Sheet", "Layout1"));
    // Two objects with different links: Enter keeps each its own.
    typed(&mut s, &["HYPERLINK", "ALL", "", "", ""]);
    assert!(s.running.is_none());
    assert_eq!((link(&s, &h[0]), link(&s, &h[1])), (to("", "Sheet", "Layout1"), None));
    typed(&mut s, &["HYPERLINK", "ALL", "", "R"]);
    assert!(s.running.is_none() && link(&s, &h[0]).is_none());
}

/// The place in a page is asked for the links to pages: one to a place in this drawing is nothing
/// but its place, which "none" would take away with the link.
#[test]
fn a_place_in_a_page_is_no_answer_for_a_place_in_the_drawing() {
    let (mut s, h) = lines(4);
    set(&mut s, json!({ "handles": [h[0]], "url": "#Layout1" }));
    set(&mut s, json!({ "handles": [h[1]], "url": "#Layout2" }));
    typed(&mut s, &["HYPERLINK", "ALL", "", "", "Sheet"]);
    assert!(s.running.is_none(), "no page, so no place in one is asked for");
    assert_eq!((link(&s, &h[0]), link(&s, &h[1])), (to("", "Sheet", "Layout1"), to("", "Sheet", "Layout2")));
    set(&mut s, json!({ "handles": [h[2]], "url": "https://example.com", "location": "p2" }));
    for (answer, place) in [("p3", "p3"), (".", "")] {
        typed(&mut s, &["HYPERLINK", "ALL", "", "", answer, ""]);
        assert!(s.running.is_none());
        assert_eq!(link(&s, &h[2]), to("https://example.com", "", place));
        assert_eq!((link(&s, &h[0]), link(&s, &h[3])), (to("", "Sheet", "Layout1"), None));
    }
}

/// Objects picked at the prompt are for the space they are in from the first pick on.
#[test]
fn another_space_shown_during_the_selection_ends_it() {
    let (mut s, h) = lines(1);
    typed(&mut s, &["HYPERLINK", "ALL"]);
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let _ = s.cmdline("");
    assert!(s.running.is_none());
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    // With every pick taken back there is nothing to keep.
    typed(&mut s, &["HYPERLINK", "ALL", "U"]);
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    typed(&mut s, &["ALL", "", "https://example.com", "", ""]);
    assert!(s.running.is_none());
    assert_eq!(link(&s, &h[0]), to("https://example.com", "", ""));
}

/// An object locked while the command asks is left out, and the command says so.
#[test]
fn an_object_locked_meanwhile_is_reported() {
    let (mut s, h) = lines(2);
    s.doc_mut().unwrap().ensure_layer("L");
    s.doc_mut().unwrap().modify_entity(Handle::parse_hex(&h[1]).unwrap(), |e| e.common.layer = "L".into()).unwrap();
    typed(&mut s, &["HYPERLINK", "ALL", "", "https://example.com", ""]);
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    let before = s.log.len();
    typed(&mut s, &[""]);
    assert!(s.running.is_none() && link(&s, &h[0]).is_some() && link(&s, &h[1]).is_none());
    assert!(s.log[before..].iter().any(|l| l.contains("locked")), "{:?}", &s.log[before..]);
}

/// A bad answer is an error for a client, not only a line in the history.
#[test]
fn a_bad_answer_is_refused() {
    let (mut s, _) = lines(1);
    typed(&mut s, &["HYPERLINK", "ALL", ""]);
    for (bad, good) in [("#".to_string(), "https://example.com"), ("x".repeat(256), "p2"), ("x".repeat(256), "")] {
        s.take_refusal();
        typed(&mut s, &[&bad]);
        assert!(s.running.is_some() && s.take_refusal().is_some(), "{bad}");
        typed(&mut s, &[good]);
        assert_eq!(s.take_refusal(), None);
    }
    assert!(s.running.is_none());
}

/// An answer the object has no room for is refused where it is given, so that another can follow.
#[test]
fn an_answer_with_no_room_is_asked_again() {
    let max = cadcraft_engine::doc::MAX_XDATA_GROUPS;
    for (free, answers) in [(1, vec!["https://example.com"]), (2, vec!["https://example.com", "p2"])] {
        let (mut s, h) = lines(1);
        let fill: Vec<Value> = (1..max - free).map(|_| json!([1000, "x"])).collect();
        s.execute("properties.set", &json!({ "handles": h, "xdata": { "FILL": fill } })).unwrap();
        typed(&mut s, &["HYPERLINK", "ALL", ""]);
        let (last, before) = answers.split_last().unwrap();
        typed(&mut s, before);
        let asked = s.prompt_text();
        s.take_refusal();
        typed(&mut s, &[last]);
        assert!(s.take_refusal().is_some());
        assert_eq!(s.prompt_text(), asked);
        // Enter for what is left to ask.
        typed(&mut s, &vec![""; answers.len()]);
        assert!(s.running.is_none());
        assert_eq!(link(&s, &h[0]), if before.is_empty() { None } else { to("https://example.com", "", "") });
    }
}

/// An object locked meanwhile is left out, so what it has no room for is no reason to refuse.
#[test]
fn a_full_object_locked_meanwhile_does_not_stop_the_others() {
    let (mut s, h) = lines(2);
    let fill: Vec<Value> = (1..cadcraft_engine::doc::MAX_XDATA_GROUPS).map(|_| json!([1000, "x"])).collect();
    s.doc_mut().unwrap().ensure_layer("L");
    s.execute("properties.set", &json!({ "handles": [h[1]], "layer": "L", "xdata": { "FILL": fill } })).unwrap();
    typed(&mut s, &["HYPERLINK", "ALL", ""]);
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    typed(&mut s, &["https://example.com", "p2", "Door"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((link(&s, &h[0]), link(&s, &h[1])), (to("https://example.com", "Door", "p2"), None));
}

/// The answers shown for Enter are what every chosen object has once it has the new address.
#[test]
fn the_defaults_are_for_all_objects_with_the_new_address() {
    let (mut s, h) = lines(3);
    set(&mut s, json!({ "handles": [h[0]], "url": "https://example.com/a", "description": "Door", "location": "p2" }));
    let default = |s: &Session| s.current_prompt().unwrap().default.unwrap();
    // Kept links: the objects without one take no text.
    typed(&mut s, &["HYPERLINK", "ALL", "", ""]);
    assert_eq!(default(&s), "p2");
    typed(&mut s, &[""]);
    assert_eq!(default(&s), "Door");
    typed(&mut s, &["", "HYPERLINK", "ALL", "", "https://example.com/b"]);
    assert!(!default(&s).contains("p2"));
    let varies = default(&s);
    typed(&mut s, &[""]);
    assert_eq!(default(&s), varies);
    typed(&mut s, &[""]);
    assert_eq!((link(&s, &h[0]), link(&s, &h[1])), (to("https://example.com/b", "Door", "p2"), to("https://example.com/b", "", "")));
}

/// A line of a script is one address, spaces included, whether or not there is a link to replace.
#[test]
fn a_script_gives_an_address_with_spaces_on_one_line() {
    let (mut s, h) = lines(1);
    for address in ["north door.pdf", "south door.pdf"] {
        s.script(&format!("HYPERLINK\nALL\n\n{address}\npage 2\nThe door\n")).unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert_eq!(link(&s, &h[0]), to(address, "The door", "page 2"));
    }
    s.script("HYPERLINK\nALL\n\nRemove\n").unwrap();
    assert_eq!(link(&s, &h[0]), None);
}

/// The address shown for the longest place there may be can be given back.
#[test]
fn a_long_place_can_be_typed_with_its_mark() {
    let (mut s, h) = lines(1);
    let place = "x".repeat(255);
    set(&mut s, json!({ "handles": h, "location": place }));
    let shown = link(&s, &h[0]).unwrap().address();
    for p in [json!({ "handles": h, "url": shown }), json!({ "handles": h, "url": format!("{shown}x") })] {
        let fits = p["url"].as_str() == Some(&shown);
        assert_eq!(s.execute("hyperlink", &p).is_ok(), fits);
        assert_eq!(s.execute("properties.set", &json!({ "handles": h, "hyperlink": p["url"] })).is_ok(), fits);
    }
}

/// Listing makes no objects: a script's last object stays the one it made.
#[test]
fn only_a_listing_is_a_report() {
    let reports = cadcraft_engine::find_command("hyperlink").unwrap().report_only;
    assert!(reports(&json!({})) && reports(&json!({ "handles": ["1"], "remove": false })));
    assert!(!reports(&json!({ "remove": true })) && !reports(&json!({ "description": null })));
}

#[test]
fn properties_show_and_set_a_link() {
    let (mut s, h) = lines(2);
    let r = s.execute("properties.set", &json!({ "handles": [h[0]], "hyperlink": "https://example.com/a" })).unwrap();
    assert_eq!((r["changed"].as_u64(), r["ignored"].as_array().map(Vec::len)), (Some(1), Some(0)));
    let p = s.execute("properties", &json!({ "handles": [h[0]] })).unwrap();
    assert_eq!(p["objects"][0]["hyperlink"]["url"], "https://example.com/a");
    let row = |s: &mut Session, hs: Value| {
        let d = s.execute("properties.describe", &json!({ "handles": hs })).unwrap();
        d["groups"][0]["rows"].as_array().unwrap().iter().find(|r| r["key"] == "hyperlink").unwrap().clone()
    };
    assert_eq!(row(&mut s, json!([h[0], h[1]]))["varies"], true);
    s.execute("properties.set", &json!({ "handles": [h[0], h[1]], "hyperlink": { "location": "Layout1", "url": "" } })).unwrap();
    let shown = row(&mut s, json!([h[0], h[1]]))["value"].as_str().unwrap().to_string();
    // What is shown can be typed again.
    s.execute("properties.set", &json!({ "handles": [h[1]], "hyperlink": "" })).unwrap();
    assert_eq!(link(&s, &h[1]), None);
    s.execute("properties.set", &json!({ "handles": [h[1]], "hyperlink": shown })).unwrap();
    assert_eq!(link(&s, &h[1]), link(&s, &h[0]));
    assert_eq!(link(&s, &h[1]), to("", "", "Layout1"));
}

/// A saved link is read back, other applications' data with it.
#[test]
fn a_link_is_kept_in_the_file() {
    let (mut s, h) = lines(1);
    s.execute("properties.set", &json!({ "handles": [h[0]], "xdata": { "ACME": [[1000, "D-07"]] }, "hyperlink": "https://example.com/門" })).unwrap();
    set(&mut s, json!({ "handles": [h[0]], "location": "p2" }));
    let want = to("https://example.com/門", "", "p2");
    // Where relative links start: without it a saved link would lead somewhere else.
    s.doc_mut().unwrap().header.set_str("HYPERLINKBASE", "details/門");
    cadcraft_io::dwg_worker::allow_in_process();
    for name in ["a.dxf", "a.dwg"] {
        let bytes = cadcraft_io::write(s.doc().unwrap(), name).unwrap();
        let read = cadcraft_io::read(&bytes, name).unwrap();
        assert_eq!(read.header.str("HYPERLINKBASE", ""), "details/門", "{name}");
        let e = read.model.iter().next().unwrap();
        assert_eq!(e.common.hyperlink(), want, "{name}: an empty text keeps the place in its place");
        assert!(cadcraft_engine::doc::xdata_of(&e.common.xdata, "ACME").is_some(), "{name}");
    }
}

/// Opens the link of the one object of a drawing saved at `path`: `(kind, address, place)`.
fn opened(path: &str, base: &str, url: &str, location: &str) -> (String, String, String) {
    let (s, h) = lines(1);
    let mut d = s.doc().unwrap().clone();
    d.header.set_str("HYPERLINKBASE", base);
    let mut s = Session::empty();
    s.open_drawing(d, "t.dxf", (!path.is_empty()).then(|| path.to_string()));
    set(&mut s, json!({ "handles": [h[0]], "url": url, "location": location }));
    let r = s.execute("hyperlink.open", &json!({ "handle": h[0] })).unwrap();
    assert_eq!(r["opened"], false, "a page or a file is never opened: {r}");
    let text = |k: &str| r[k].as_str().unwrap_or_default().to_string();
    assert!(!text("message").is_empty());
    (text("kind"), text("address"), text("place"))
}

#[test]
fn a_link_to_a_place_shows_it() {
    let (mut s, h) = lines(2);
    let open = |s: &mut Session, h: &str| s.execute("hyperlink.open", &json!({ "handle": h }));
    s.doc_mut().unwrap().ensure_layer("Walls");
    s.execute("view", &json!({ "option": "save", "name": "North door", "layerSnapshot": true })).unwrap();
    s.execute("layer.set", &json!({ "name": "Walls", "frozen": true })).unwrap();
    set(&mut s, json!({ "handles": [h[0]], "url": "#layout1" }));
    set(&mut s, json!({ "handles": [h[1]], "url": "#north DOOR" }));
    assert_eq!(open(&mut s, &h[0]).unwrap()["opened"], true);
    assert_eq!(s.space().layout(), Some("Layout1"));
    assert_eq!(open(&mut s, &h[1]).unwrap()["kind"], "place");
    assert_eq!(s.space().layout(), None, "the view is one of the model");
    // The view put the layers back; that is a step of its own to undo.
    let frozen = |s: &Session| s.doc().unwrap().layers.iter().find(|l| l.name == "Walls").unwrap().frozen;
    assert!(!frozen(&s));
    s.undo().unwrap();
    assert!(frozen(&s) && link(&s, &h[1]).is_some());
    set(&mut s, json!({ "handles": [h[0]], "url": "#Layout9" }));
    assert!(open(&mut s, &h[0]).unwrap_err().to_string().contains("Layout9"));
}

#[test]
fn one_link_is_opened_at_a_time() {
    let (mut s, h) = lines(3);
    set(&mut s, json!({ "handles": [h[0], h[1]], "url": "#Layout1" }));
    s.execute("select", &json!({ "handles": h })).unwrap();
    // An object without a link beside them doesn't matter, nor that two have the same one.
    assert_eq!(s.execute("hyperlink.open", &json!({})).unwrap()["opened"], true);
    set(&mut s, json!({ "handles": [h[1]], "url": "#Model" }));
    s.execute("select", &json!({ "handles": h })).unwrap();
    assert!(s.execute("hyperlink.open", &json!({})).is_err(), "two different links");
    assert!(s.execute("hyperlink.open", &json!({ "handle": h[2] })).is_err(), "no link");
}

#[test]
fn where_a_link_leads() {
    let dir = std::env::temp_dir();
    let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let doc = at("plan.dwg");
    let kind = |k: &str, a: &str, p: &str| (k.to_string(), a.to_string(), p.to_string());
    // Pages: a place on one is its fragment. A mail address has none.
    assert_eq!(opened(&doc, "", "https://example.com/a", "p2"), kind("page", "https://example.com/a#p2", ""));
    assert_eq!(opened(&doc, "", "www.example.com", ""), kind("page", "https://www.example.com", ""));
    assert_eq!(opened(&doc, "", "mailto:a@example.com", "p2"), kind("page", "mailto:a@example.com", ""));
    // Drawings, from the folder of this one or from the base.
    assert_eq!(opened(&doc, "", "site.DWG", "Layout2"), kind("drawing", &at("site.DWG"), "Layout2"));
    let (k, a, _) = opened(&doc, "details", "door.dxf", "");
    assert_eq!((k.as_str(), std::path::Path::new(&a)), ("drawing", dir.join("details").join("door.dxf").as_path()));
    // The top folder is a base too.
    let top = opened(&doc, "/", "door.dxf", "");
    assert_eq!(top.0, "drawing");
    assert_eq!(top, opened(&doc, "", "/door.dxf", ""));
    let file = std::path::Path::new(&top.1);
    assert!(file.has_root() && file.ends_with("door.dxf") && file.parent().is_some_and(|p| p.parent().is_none()), "{file:?}");
    assert_eq!(opened(&doc, "https://example.com/set/", "door.html", ""), kind("page", "https://example.com/set/door.html", ""));
    // The base is for relative links only.
    assert_eq!(opened(&doc, "https://example.com", &at("site.dwg"), "").0, "drawing");
}

/// The link and its base come with the drawing: what could run, or reach another computer, is
/// named and no more.
#[test]
fn what_a_link_may_not_open() {
    let doc = std::env::temp_dir().join("plan.dwg").to_string_lossy().into_owned();
    for url in [
        "javascript:alert(1)",
        "data:text/html,x",
        "ms-settings:display",
        "ftp://example.com/a.dwg",
        "https://",
        "run.lsp",
        "setup.exe",
        "plan.dwg.exe",
        "sheet.pdf",
        "folder",
        "\\\\server\\share\\a.dwg",
        "//server/share/a.dwg",
        "file://server/share/a.dwg",
    ] {
        assert_eq!(opened(&doc, "", url, "").0, "other", "{url}");
    }
    for base in ["\\\\server\\share", "//server/share", "file://server/share", "javascript:"] {
        assert_eq!(opened(&doc, base, "a.dwg", "").0, "other", "{base}");
    }
    assert_eq!(opened("", "", "a.dwg", "").0, "other", "a drawing not saved has no folder");
    // Longer than HYPERLINK takes, as only a file can bring it.
    let link = Hyperlink { url: format!("{}.dwg", "a/".repeat(50_000)), ..Hyperlink::default() };
    assert!(matches!(link_target(&link, Some(std::path::Path::new(&doc)), ""), LinkTarget::Other(..)));
    // A web address that is within the limit alone, but not with its place, is too long, and no
    // file path.
    let path = std::path::Path::new(&doc);
    for start in ["https://example.com/", "www.example.com/", "mailto:a@example.com?subject="] {
        // The `www.` address gets `https://` in front, 8 bytes more.
        let len = if start.starts_with("www.") { 2_035 } else { 2_040 };
        let url = format!("{start}{}", "a".repeat(len - start.len()));
        // With a base too: it is for relative links, and a web address is none.
        for base in ["", "details"] {
            let with =
                |location: &str| link_target(&Hyperlink { url: url.clone(), location: location.into(), ..Hyperlink::default() }, Some(path), base);
            assert!(matches!(with(""), LinkTarget::Page(_)), "{start} {base}: fits alone");
            let mail = start.starts_with("mailto:");
            match with("Layout10") {
                LinkTarget::Page(_) if mail => {}
                LinkTarget::Other(_, why) => assert_eq!(why, "The address is too long to open.", "{start} {base}"),
                other => panic!("{start} {base}: {other:?}"),
            }
        }
    }
    // A `www.` address is within the limit only with its `https://` in front.
    let url = format!("www.example.com/{}", "a".repeat(2_045 - "www.example.com/".len()));
    for base in ["", "details"] {
        let link = Hyperlink { url: url.clone(), ..Hyperlink::default() };
        assert!(matches!(link_target(&link, Some(path), base), LinkTarget::Other(_, why) if why == "The address is too long to open."), "{base}");
    }
}
