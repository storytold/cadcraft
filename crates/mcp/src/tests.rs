//! An agent completes realistic drafting tasks through MCP only, and verifies through MCP only.

use serde_json::{Value, json};

use crate::{Headless, Server};

/// Send one JSON-RPC request to the server and return the parsed reply; fails the test if the
/// server does not answer or answers with invalid JSON.
fn call(s: &mut Server, id: u64, method: &str, params: Value) -> Value {
    let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
    let r = s.handle_line(&line).expect("reply");
    serde_json::from_str(&r).unwrap()
}

/// Call an MCP tool and return its decoded result: JSON text is parsed, an image is passed
/// through, and a tool error fails the test with the reported message.
fn tool(s: &mut Server, name: &str, args: Value) -> Value {
    let r = call(s, 99, "tools/call", json!({"name": name, "arguments": args}));
    let c = &r["result"]["content"][0];
    assert_ne!(r["result"]["isError"], json!(true), "{name} failed: {c}");
    if c["type"] == "text" { serde_json::from_str(c["text"].as_str().unwrap()).unwrap_or(Value::Null) } else { c.clone() }
}

/// The MCP handshake works: `initialize` names the server, the `initialized` notification is
/// accepted, `tools/list` offers the command line, and an unknown method is -32601.
#[test]
fn lifecycle_and_tools() {
    let mut s = Server::new(Box::new(Headless::default()));
    let init = call(&mut s, 1, "initialize", json!({"protocolVersion": "2025-06-18"}));
    assert_eq!(init["result"]["serverInfo"]["name"], "cadcraft");
    assert!(s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
    assert!(s.is_initialized());
    let tools = call(&mut s, 2, "tools/list", json!({}));
    assert!(tools["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "command_line"));
    let bad = call(&mut s, 3, "nope", json!({}));
    assert_eq!(bad["error"]["code"], -32601);
}

/// Guards that an agent can complete a drawing (plate, holes, layer, text) using only the MCP
/// tools, and verify it only through MCP: counts, selection queries, undo and a PNG render.
#[test]
fn agent_draws_a_plate_with_holes() {
    let mut s = Server::new(Box::new(Headless::default()));
    // Task 1: an outline via the command line, AutoCAD style.
    tool(&mut s, "command_line", json!({"text": "rectang 0,0 100,60"}));
    // Task 2: four holes with JSON.
    for (x, y) in [(10, 10), (90, 10), (10, 50), (90, 50)] {
        tool(&mut s, "execute", json!({"command": "circle", "params": {"center": [x, y], "radius": 4}}));
    }
    // Task 3: a layer and a centre line on it.
    tool(&mut s, "execute", json!({"command": "layer.new", "params": {"name": "Center", "color": "red", "current": true}}));
    tool(&mut s, "command_line", json!({"text": "line -5,30 105,30"}));
    tool(&mut s, "command_line", json!({"text": ""}));
    // Task 4: a script with text. TEXT keeps asking for further lines until an empty one, as in
    // AutoCAD, so the script ends it with a blank line (= Enter).
    let r = tool(&mut s, "script", json!({"text": "TEXT 0,-10 5 0 PLATE 100x60\n\n"}));
    assert_eq!(r["state"]["running"], Value::Null, "TEXT must be finished: {r}");
    // Verify only through MCP.
    let d = tool(&mut s, "inspect_drawing", json!({}));
    assert_eq!(d["counts"]["Circle"], 4);
    assert_eq!(d["counts"]["Polyline"], 1);
    assert_eq!(d["counts"]["Line"], 1);
    assert_eq!(d["counts"]["Text"], 1);
    let lines = tool(&mut s, "query_entities", json!({"type": "Line", "layer": "Center"}));
    assert_eq!(lines["count"], 1);
    // Task 5: undo the text, check, then render.
    let u = tool(&mut s, "execute", json!({"command": "undo"}));
    assert_eq!(u["undone"], json!(["Single Line Text"]), "{u}");
    let d = tool(&mut s, "inspect_drawing", json!({"entities": false}));
    assert!(d["counts"].get("Text").is_none());
    assert_eq!(d["counts"]["Circle"], 4);
    assert_eq!(d["counts"]["Polyline"], 1);
    assert_eq!(d["counts"]["Line"], 1);
    let lines = tool(&mut s, "query_entities", json!({"type": "Line", "layer": "Center"}));
    assert_eq!(lines["count"], 1, "the centre line must survive undoing the text");
    let img = tool(&mut s, "render", json!({"width": 320, "height": 200}));
    assert_eq!(img["type"], "image");
    assert!(img["data"].as_str().unwrap().len() > 100);
}

/// #3635: headless, nothing gives a LISP routine frames: a long one in a script or typed at the
/// command line runs to its end before the call returns, and the next LISP line runs.
#[test]
fn headless_lisp_routines_run_to_their_end() {
    let mut s = Server::new(Box::new(Headless::default()));
    let long = "(progn (repeat 1000000 (setq x 1)) (princ \"done\"))";
    let lines = |r: &Value| r["output"].as_array().cloned().unwrap_or_default();
    let r = tool(&mut s, "script", json!({"text": format!("{long}\n(setq y (+ x 1))\n")}));
    assert!(lines(&r).contains(&json!("done")) && r.get("error").is_none(), "{r}");
    let r = tool(&mut s, "command_line", json!({"text": long}));
    assert!(lines(&r).contains(&json!("done")) && r.get("error").is_none(), "{r}");
    let r = tool(&mut s, "command_line", json!({"text": "!y"}));
    assert!(lines(&r).contains(&json!("2")), "{r}");
    // Enter repeats a LISP command; the control method runs it on as a typed line does.
    let mut h = Headless::default();
    let mut call = |method: &str, params: Value| crate::Backend::call(&mut h, method, params).unwrap();
    call("cmdline.input", json!({"text": format!("(defun c:spin () {long})")}));
    assert!(lines(&call("cmdline.input", json!({"text": "spin"}))).contains(&json!("done")));
    let r = call("cmdline.key", json!({"key": "enter"}));
    assert!(lines(&r).contains(&json!("done")) && r.get("error").is_none(), "{r}");
}

/// Guards that bad input is reported, not fatal: a refused command and a screenshot without a
/// UI are `isError` results, and malformed JSON is a parse error (-32700).
#[test]
fn errors_are_tool_errors_not_crashes() {
    let mut s = Server::new(Box::new(Headless::default()));
    let r = call(&mut s, 1, "tools/call", json!({"name": "execute", "arguments": {"command": "circle", "params": {"center": "x"}}}));
    assert_eq!(r["result"]["isError"], true);
    let r = call(&mut s, 2, "tools/call", json!({"name": "screenshot", "arguments": {}}));
    assert_eq!(r["result"]["isError"], true);
    assert!(s.handle_line("{not json").unwrap().contains("-32700"));
}

/// Unknown tools and arguments that don't fit a tool's schema are invalid params (-32602), never
/// guessed at; an empty batch is one Invalid Request.
#[test]
fn bad_tool_calls_are_invalid_params() {
    let mut s = Server::new(Box::new(Headless::default()));
    tool(&mut s, "command_line", json!({"text": "circle 0,0 1"}));
    let bad = [
        json!({"name": "nope", "arguments": {}}),
        json!({"name": "command_line", "arguments": {}}),
        json!({"name": "command_line", "arguments": {"text": 5}}),
        json!({"name": "command_line", "arguments": "circle 1,1 1"}),
        json!({"name": "script", "arguments": {}}),
        json!({"name": "query_entities", "arguments": {"window": [-5, -5, 5, 5]}}),
        json!({"name": "query_entities", "arguments": {"window": [[-5, -5]]}}),
        json!({"name": "query_entities", "arguments": {"window": {"min": [-5, -5], "max": [5, 5]}}}),
        json!({"name": "query_entities", "arguments": {"type": 7}}),
        json!({"name": "query_entities", "arguments": {"layer": ["0"]}}),
        json!({"name": "query_entities", "arguments": {"offset": -1}}),
        json!({"name": "query_entities", "arguments": {"selected": "true"}}),
        json!({"name": "query_entities", "arguments": {"selected": 1}}),
        json!({"name": "query_entities", "arguments": {"brief": "true"}}),
        json!({"name": "inspect_drawing", "arguments": {"layers": "yes"}}),
        json!({"name": "save", "arguments": {"version": true}}),
        json!({"name": "save", "arguments": {"version": 2000.5}}),
        json!({"name": "save", "arguments": {"version": 2001}}),
        json!({"name": "save", "arguments": {"version": "2001"}}),
        // A union without an enum exercises type validation separately from allowed years.
        json!({"name": "query_entities", "arguments": {"xdata": 3}}),
    ];
    for (i, params) in bad.into_iter().enumerate() {
        let r = call(&mut s, i as u64, "tools/call", params.clone());
        assert_eq!(r["error"]["code"], -32602, "{params} -> {r}");
    }
    for xdata in [json!(true), json!("APP"), json!(["APP"])] {
        tool(&mut s, "query_entities", json!({"xdata": xdata}));
    }
    // Nothing was typed: the circle is still the only object and no command is running.
    let d = tool(&mut s, "inspect_drawing", json!({"entities": false}));
    assert_eq!(d["entityCount"], 1, "{d}");
    assert_eq!(s.handle_line("[]").map(|r| serde_json::from_str::<Value>(&r).unwrap()["error"]["code"].clone()), Some(json!(-32600)));
}

/// `open` reads both DXF and DWG, so `tools/list` must advertise both (#1875).
#[test]
fn open_tool_description_names_dxf_and_dwg() {
    let mut s = Server::new(Box::new(Headless::default()));
    let tools = call(&mut s, 1, "tools/list", json!({}));
    let open = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "open").unwrap();
    let desc = open["description"].as_str().unwrap();
    assert!(desc.contains("DXF"), "`open` must still name DXF: {desc}");
    assert!(desc.contains("DWG"), "`open` reads DWG too: {desc}");
}

/// Guards that `query_entities` advertises its `selected` filter and honours it (active-space
/// selection only, both ways) without changing the drawing.
#[test]
fn query_entities_selection_filter_is_discoverable_and_forwarded() {
    let mut s = Server::new(Box::new(Headless::default()));
    let tools = call(&mut s, 1, "tools/list", json!({}));
    let query = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "query_entities").unwrap();
    assert_eq!(query["inputSchema"]["properties"]["selected"]["type"], "boolean");
    tool(&mut s, "execute", json!({"command": "circle", "params": {"center": [0, 0], "radius": 2}}));
    tool(&mut s, "execute", json!({"command": "circle", "params": {"center": [10, 0], "radius": 2}}));
    assert_eq!(tool(&mut s, "query_entities", json!({"selected": true}))["count"], 0);
    tool(&mut s, "execute", json!({"command": "select", "params": {"window": [[-3, -3], [3, 3]]}}));
    let before = tool(&mut s, "inspect_drawing", json!({}));
    let selected = tool(&mut s, "query_entities", json!({"selected": true, "type": "Circle"}));
    assert_eq!(selected["count"], 1);
    assert_eq!(selected["entities"][0]["geometry"]["center"]["x"], 0.0);
    assert_eq!(tool(&mut s, "query_entities", json!({"selected": false}))["count"], 2);
    assert_eq!(tool(&mut s, "inspect_drawing", json!({})), before);
}

/// `count` is every match while `returned` is the page; a window matches geometry, not bounding boxes.
#[test]
fn query_entities_pages_and_windows_by_geometry() {
    let mut s = Server::new(Box::new(Headless::default()));
    for c in ["circle 0,0 1", "circle 100,100 1", "circle 200,0 1"] {
        tool(&mut s, "command_line", json!({"text": c}));
    }
    // An arc whose bounding box covers the window but whose curve stays outside it.
    tool(&mut s, "execute", json!({"command": "arc", "params": {"p1": [40, 0], "p2": [50, 10], "p3": [60, 0]}}));
    let r = tool(&mut s, "query_entities", json!({"type": "Circle", "limit": 1, "offset": 1}));
    assert_eq!((r["count"].clone(), r["returned"].clone()), (json!(3), json!(1)), "{r}");
    assert_eq!(r["entities"][0]["geometry"]["center"]["x"], 100.0, "{r}");
    let r = tool(&mut s, "query_entities", json!({"window": [[45, 1], [55, 5]]}));
    assert_eq!(r["count"], 0, "the arc passes above this window: {r}");
    let r = tool(&mut s, "query_entities", json!({"window": [[-5, -5], [55, 5]]}));
    assert_eq!(r["count"], 2, "the circle at 0,0 and the arc crossing the window: {r}");
    let r = tool(&mut s, "query_entities", json!({"window": [[-5, -5], [55, 5]], "crossing": false}));
    assert_eq!(r["count"], 1, "only the circle is entirely inside: {r}");
}

/// Guards that the `list_commands` filter matches ids, labels and aliases but not parameter
/// docs, so searching `circle` does not return QSELECT merely for mentioning circles.
#[test]
fn list_commands_filter_matches_names_not_docs() {
    let mut s = Server::new(Box::new(Headless::default()));
    let r = tool(&mut s, "list_commands", json!({"filter": "circle"}));
    let ids: Vec<&str> = r.as_array().unwrap().iter().filter_map(|c| c["id"].as_str()).collect();
    assert!(ids.contains(&"circle"), "{ids:?}");
    assert!(!ids.contains(&"qselect"), "QSELECT only mentions circles in its docs: {ids:?}");
    let r = tool(&mut s, "list_commands", json!({"filter": "pl"}));
    assert!(r.as_array().unwrap().iter().any(|c| c["id"] == "pline"), "aliases and ids match");
}

/// Guards that `find_text` returns TEXT and MTEXT with their placement, strips MTEXT formatting,
/// and filters by text, layer and window; a windowed render keeps that area's aspect ratio.
#[test]
fn find_text_reads_texts_and_render_shows_one_area() {
    let mut s = Server::new(Box::new(Headless::default()));
    call(&mut s, 1, "initialize", json!({"protocolVersion": "2025-06-18"}));
    tool(&mut s, "execute", json!({"command": "layer.new", "params": {"name": "Texto"}}));
    tool(&mut s, "execute", json!({"command": "text", "params": {"at": [1, 1], "height": 0.15, "text": "RECAMARA 1"}}));
    tool(&mut s, "execute", json!({"command": "text", "params": {"at": [50, 1], "height": 0.15, "text": "COCINA"}}));
    tool(
        &mut s,
        "execute",
        json!({"command": "mtext", "params": {"at": [1, 5], "height": 0.2, "width": 5, "text": "{\\fArial|b1;PLANTA} BAJA\\PNIVEL 0.00"}}),
    );
    tool(&mut s, "execute", json!({"command": "rectang", "params": {"p1": [0, 0], "p2": [10, 5]}}));

    let all = tool(&mut s, "find_text", json!({}));
    assert_eq!(all["count"], 3);
    let r = tool(&mut s, "find_text", json!({"contains": "recamara"}));
    assert_eq!(r["count"], 1);
    assert_eq!(r["texts"][0]["text"], "RECAMARA 1");
    assert_eq!(r["texts"][0]["at"], json!([1.0, 1.0]));
    assert_eq!(r["texts"][0]["height"], 0.15);
    // Multiline text comes back readable, without its formatting codes.
    let m = tool(&mut s, "find_text", json!({"contains": "planta"}));
    let t = m["texts"][0]["text"].as_str().unwrap();
    assert!(t.contains("PLANTA BAJA") && t.contains("NIVEL 0.00") && !t.contains('\\') && !t.contains('{'), "{t}");
    // By area: only what is inside the window.
    let w = tool(&mut s, "find_text", json!({"window": [[-1, -1], [20, 20]]}));
    assert_eq!(w["count"], 2);
    assert_eq!(tool(&mut s, "find_text", json!({"layer": "nope"}))["count"], 0);

    // A render of one area takes the area's shape.
    let r = call(&mut s, 9, "tools/call", json!({"name": "render", "arguments": {"window": [[0, 0], [10, 5]]}}));
    let c = &r["result"]["content"][0];
    assert_eq!(c["type"], "image", "{r}");
    let png = cadcraft_engine::cmd::file::base64_decode(c["data"].as_str().unwrap()).unwrap();
    let (w, h) = (u32::from_be_bytes(png[16..20].try_into().unwrap()), u32::from_be_bytes(png[20..24].try_into().unwrap()));
    assert_eq!((w, h), (1600, 800));
}

/// Guards #3011: `find_text` filters by `query` as it does by `contains`, instead of ignoring it
/// and returning every text.
#[test]
fn find_text_filters_by_query() {
    let mut s = Server::new(Box::new(Headless::default()));
    call(&mut s, 1, "initialize", json!({"protocolVersion": "2025-06-18"}));
    tool(&mut s, "execute", json!({"command": "text", "params": {"at": [1, 1], "height": 0.15, "text": "RECAMARA 1"}}));
    tool(&mut s, "execute", json!({"command": "text", "params": {"at": [50, 1], "height": 0.15, "text": "COCINA"}}));
    assert_eq!(tool(&mut s, "find_text", json!({}))["count"], 2);
    let r = tool(&mut s, "find_text", json!({"query": "cocina"}));
    assert_eq!((r["count"].as_u64(), r["texts"][0]["text"].as_str()), (Some(1), Some("COCINA")), "{r}");
    assert_eq!(tool(&mut s, "find_text", json!({"query": "nada"}))["count"], 0);
    // `contains` and `query` that disagree are an error, not a silent choice; equal ones are fine.
    assert!(
        call(&mut s, 9, "tools/call", json!({"name": "find_text", "arguments": {"contains": "recamara", "query": "cocina"}}))["result"]["isError"]
            == true
    );
    assert_eq!(tool(&mut s, "find_text", json!({"contains": "recamara", "query": "RECAMARA"}))["count"], 1);
}

/// `find_text` declares `tag`, `block` and `layout`, so a client that goes by the schema can send them.
#[test]
fn find_text_schema_declares_the_attribute_and_layout_filters() {
    let mut s = Server::new(Box::new(Headless::default()));
    let tools = call(&mut s, 1, "tools/list", json!({}));
    let find = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "find_text").unwrap();
    for k in ["tag", "block", "layout"] {
        assert_eq!(find["inputSchema"]["properties"][k]["type"], "string", "{k}");
    }
}

/// Guards a lazy Remote bridge: it serves tools without the app, reports how to start it
/// (`--control`), and reaches the app once that app starts listening on the port.
#[test]
fn a_lazy_bridge_starts_without_the_app_and_says_how_to_open_it() {
    // Nothing listens on a port that was just freed.
    let addr = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    };
    let mut s = Server::new(Box::new(crate::Remote::lazy(&addr, false)));
    let init = call(&mut s, 1, "initialize", json!({"protocolVersion": "2025-06-18"}));
    assert_eq!(init["result"]["serverInfo"]["name"], "cadcraft");
    let tools = call(&mut s, 2, "tools/list", json!({}));
    assert!(tools["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "screenshot"));
    let r = call(&mut s, 3, "tools/call", json!({"name": "command_line", "arguments": {"text": "line 0,0 1,1"}}));
    assert_eq!(r["result"]["isError"], json!(true));
    let msg = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(msg.contains("not answering") && msg.contains("--control"), "{msg}");

    // Once the app listens (and has written its token), the next call reaches it.
    let listener = std::net::TcpListener::bind(&addr).unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = crate::control_token::issue(port).unwrap();
    let app = std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        let (sock, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(sock.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let hello = serde_json::from_str::<Value>(&line).unwrap();
        let proof = crate::control_token::server_proof(&token, hello["params"]["nonce"].as_str().unwrap());
        writeln!(&sock, "{}", json!({"ok": true, "result": {"proof": proof}})).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        let id = serde_json::from_str::<Value>(&line).unwrap()["id"].clone();
        writeln!(&sock, "{}", json!({"id": id, "ok": true, "result": {"prompt": "Command:"}})).unwrap();
    });
    let r = call(&mut s, 4, "tools/call", json!({"name": "command_line", "arguments": {"text": ""}}));
    assert_ne!(r["result"]["isError"], json!(true), "{r}");
    app.join().unwrap();
    crate::control_token::revoke(port);
}

/// The pixels of a `render` tool result.
fn render_pixels(s: &mut Server, args: Value) -> tiny_skia::Pixmap {
    let img = tool(s, "render", args);
    assert_eq!(img["type"], "image", "{img}");
    let png = cadcraft_engine::cmd::file::base64_decode(img["data"].as_str().unwrap()).unwrap();
    tiny_skia::Pixmap::decode_png(&png).unwrap()
}

/// The RGB of pixel (x, y).
fn rgb(pm: &tiny_skia::Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let c = pm.pixel(x, y).unwrap();
    (c.red(), c.green(), c.blue())
}

/// The pixel of the middle column that differs most from the corner: what the line along the
/// middle of the image is drawn with.
fn ink(pm: &tiny_skia::Pixmap) -> (u8, u8, u8) {
    let bg = rgb(pm, 0, 0);
    let far = |c: &(u8, u8, u8)| bg.0.abs_diff(c.0) as u32 + bg.1.abs_diff(c.1) as u32 + bg.2.abs_diff(c.2) as u32;
    (0..pm.height()).map(|y| rgb(pm, pm.width() / 2, y)).max_by_key(far).unwrap()
}

/// A drawing with one line along y = 0: colour 7 (layer 0's colour), or red on a red layer.
fn line_drawing(red: bool) -> Server {
    let mut s = Server::new(Box::new(Headless::default()));
    if red {
        tool(&mut s, "execute", json!({"command": "layer.new", "params": {"name": "Red", "color": "red", "current": true}}));
    }
    tool(&mut s, "execute", json!({"command": "line", "params": {"points": [[0, 0], [10, 0]]}}));
    s
}

/// Around the line, which runs along the middle of pixel row 20 of a 120 x 40 image (not on a
/// pixel edge, so it isn't blended across two rows).
const WINDOW: [[f64; 2]; 2] = [[-1.0, -1.95], [11.0, 2.05]];

/// Guards #803: `render` draws on the background asked for (`white`, `paper`, `#rrggbb`) and a
/// colour-7 line follows it, as on a plot: dark on white, light on the dark canvas, which stays
/// the default.
#[test]
fn render_draws_on_the_background_asked_for() {
    let mut s = line_drawing(false);
    let dark = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40}));
    assert_eq!(rgb(&dark, 0, 0), (33, 40, 48), "the default stays the dark canvas");
    let (r, g, b) = ink(&dark);
    assert!(r > 200 && g > 200 && b > 200, "colour 7 is light on the dark canvas: {:?}", (r, g, b));
    for bg in ["white", "paper", "WHITE"] {
        let pm = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "background": bg}));
        let (w, h) = (pm.width(), pm.height());
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(rgb(&pm, x, y), (255, 255, 255), "{bg}: corner ({x}, {y})");
        }
        let (r, g, b) = ink(&pm);
        assert!(r < 128 && g < 128 && b < 128, "{bg}: colour 7 is drawn dark on white: {:?}", (r, g, b));
    }
    let pm = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "background": "#336699"}));
    assert_eq!(rgb(&pm, 0, 0), (0x33, 0x66, 0x99));
    let pm = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "background": "dark"}));
    assert_eq!(rgb(&pm, 0, 0), (33, 40, 48));
}

/// Guards #803: `plot_style` draws with a built-in plot style table: `monochrome.ctb` turns a red
/// line black, which without one stays red.
#[test]
fn render_draws_with_the_plot_style_asked_for() {
    let mut s = line_drawing(true);
    let plain = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "background": "white"}));
    let (r, g, b) = ink(&plain);
    assert!(r > 200 && g < 100 && b < 100, "red without a plot style: {:?}", (r, g, b));
    for table in ["monochrome.ctb", "Monochrome", "monochrome.CTB"] {
        let pm = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "background": "white", "plot_style": table}));
        let (r, g, b) = ink(&pm);
        assert!(r < 100 && r == g && g == b, "{table}: red plots black: {:?}", (r, g, b));
    }
    let pm = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "background": "white", "plot_style": "grayscale.ctb"}));
    let (r, g, b) = ink(&pm);
    assert!(r == g && g == b, "grayscale.ctb draws red grey: {:?}", (r, g, b));
}

/// Guards #803: a plot style alone plots on white, as on paper, so `monochrome.ctb` doesn't draw
/// black on the dark canvas; `background` still wins, and `plot_style: "none"` keeps the canvas
/// and the objects' colours.
#[test]
fn render_with_a_plot_style_plots_on_white() {
    for red in [false, true] {
        let mut s = line_drawing(red);
        for table in ["monochrome.ctb", "grayscale.ctb"] {
            let pm = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "plot_style": table}));
            assert_eq!(rgb(&pm, 0, 0), (255, 255, 255), "{table} without a background plots on white");
            let (r, g, b) = ink(&pm);
            assert!(r == g && g == b && r < 128, "{table}, red {red}: drawn dark grey or black on white: {:?}", (r, g, b));
        }
        let pm = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "plot_style": "monochrome.ctb", "background": "dark"}));
        assert_eq!(rgb(&pm, 0, 0), (33, 40, 48), "an explicit background wins");
        for none in ["none", ""] {
            let pm = render_pixels(&mut s, json!({"window": WINDOW, "width": 120, "height": 40, "plot_style": none}));
            assert_eq!(rgb(&pm, 0, 0), (33, 40, 48), "{none:?} keeps the dark canvas");
            let (r, g, b) = ink(&pm);
            let light = r > 200 && g > 200 && b > 200;
            assert!(if red { r > 200 && g < 100 && b < 100 } else { light }, "{none:?}, red {red}: own colour {:?}", (r, g, b));
        }
    }
}

/// Guards #803: an unknown `background` or `plot_style` is refused with what is accepted, not
/// drawn some other way; a value of the wrong type is invalid params.
#[test]
fn render_refuses_unknown_backgrounds_and_plot_styles() {
    let mut s = line_drawing(false);
    for (args, wants) in [
        (json!({"background": "purple"}), "#rrggbb"),
        (json!({"background": "#12345"}), "#rrggbb"),
        (json!({"background": "336699"}), "#rrggbb"),
        (json!({"background": ""}), "#rrggbb"),
        (json!({"plot_style": "nope.ctb"}), "monochrome.ctb"),
        (json!({"plot_style": "default.ctx"}), "monochrome.ctb"),
    ] {
        let r = call(&mut s, 1, "tools/call", json!({"name": "render", "arguments": args.clone()}));
        assert_eq!(r["result"]["isError"], json!(true), "{args} must be refused, not drawn");
        let msg = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg.contains(wants), "{args}: {msg}");
    }
    for args in [json!({"background": 7}), json!({"plot_style": ["monochrome.ctb"]})] {
        let r = call(&mut s, 2, "tools/call", json!({"name": "render", "arguments": args.clone()}));
        assert_eq!(r["error"]["code"], -32602, "{args} must be invalid params");
    }
    // The headless control method refuses them too.
    let mut h = Headless::default();
    assert!(crate::Backend::call(&mut h, "ui.render", json!({"background": "purple"})).is_err());
    assert!(crate::Backend::call(&mut h, "ui.render", json!({"plot_style": 3})).is_err());
}

#[test]
fn legacy_protocol_routing_and_version_negotiation() {
    let mut s = Server::new(Box::new(Headless::default()));
    assert!(s.handle_line(r#"{"method":"notifications/initialized"}"#).is_none());
    assert!(s.is_initialized());
    for (params, expected) in
        [(json!(null), "2025-06-18"), (json!({"protocolVersion":"2024-11-05"}), "2024-11-05"), (json!({"protocolVersion":"other"}), "2025-06-18")]
    {
        let response = call(&mut s, 1, "initialize", params);
        assert_eq!(response["result"]["protocolVersion"], expected);
        assert_eq!(response["result"]["serverInfo"]["title"], "CADCraft");
        assert!(response["result"]["instructions"].as_str().unwrap().contains("Backend:"));
    }
    let response: Value =
        serde_json::from_str(&s.handle_line(r#"[{"id":[1],"method":"ping","params":5},{"method":"ignored"},{"result":1},{}]"#).unwrap()).unwrap();
    assert_eq!(
        response,
        json!([{"jsonrpc":"2.0","id":[1],"result":{}},{"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"missing `method`"}}])
    );
}

/// A folder of this test's own, made here so nothing else put it there first, and removed when the
/// test ends, also when it fails.
struct TestDir(std::path::PathBuf);

impl TestDir {
    /// A new folder named after `tag`: creating it must not find one already there, such as one a
    /// failed run with the same process id left behind.
    fn fresh(tag: &str) -> TestDir {
        let mut n = 0u32;
        loop {
            let dir = std::env::temp_dir().join(format!("{tag}-{}-{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return TestDir(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => panic!("{}: {e}", dir.display()),
            }
        }
    }
}

impl Drop for TestDir {
    /// Removes the folder and all it holds.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// With a read root and no write root (the read-only use #1931 asks for), an agent still draws,
/// reads and renders, but no route writes a file outside: the save tool, `execute` of the
/// writers, a save hidden mid-line at the command line and one in a script. Carried from #1973's
/// read-only mode tests.
#[test]
fn a_read_root_alone_still_draws_but_writes_nothing() {
    let base = TestDir::fresh("cc-mcp-readonly");
    let (inside, outside) = (base.0.join("in"), base.0.join("outside"));
    std::fs::create_dir(&inside).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let roots = cadcraft_engine::file_access::AutomationRoots::new(Some(&inside), None).unwrap();
    let mut s = Server::new(Box::new(Headless::default().with_automation_roots(roots)));
    let _ = call(&mut s, 1, "initialize", json!({"protocolVersion": "2025-06-18"}));
    let _ = s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);

    tool(&mut s, "command_line", json!({"text": "rectang 0,0 100,60"}));
    tool(&mut s, "execute", json!({"command": "circle", "params": {"center": [10, 10], "radius": 4}}));
    assert_eq!(tool(&mut s, "inspect_drawing", json!({}))["entityCount"], 2, "drawing edits are allowed");
    assert_eq!(tool(&mut s, "render", json!({}))["type"], json!("image"), "a render without `path` writes nothing");

    let out = |n: &str| outside.join(n).to_string_lossy().into_owned();
    let refused = |s: &mut Server, name: &str, args: Value| {
        let r = call(s, 98, "tools/call", json!({"name": name, "arguments": args}));
        assert_eq!(r["result"]["isError"], json!(true), "{name} was not refused: {r}");
        r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
    };
    refused(&mut s, "save", json!({"path": out("a.dxf")}));
    refused(&mut s, "execute", json!({"command": "saveas", "params": {"path": out("b.dxf")}}));
    refused(&mut s, "execute", json!({"command": "wblock", "params": {"path": out("c.dxf")}}));
    // With something on the sheet, only the write is left to refuse.
    tool(&mut s, "execute", json!({"command": "layout.set", "params": {"name": "Layout1"}}));
    tool(&mut s, "execute", json!({"command": "line", "params": {"points": [[0, 0], [90, 0]]}}));
    let why = refused(&mut s, "execute", json!({"command": "exportlayout", "params": {"path": out("g.dxf")}}));
    assert!(why.contains("automation"), "{why}");
    refused(&mut s, "render", json!({"path": out("d.png")}));
    let _ = call(&mut s, 97, "tools/call", json!({"name": "command_line", "arguments": {"text": format!("zoom e save {}", out("e.dxf"))}}));
    let _ = call(&mut s, 96, "tools/call", json!({"name": "script", "arguments": {"text": format!("circle 0,0 1\nsave {}\n", out("f.dxf"))}}));
    let r = call(&mut s, 95, "tools/call", json!({"name": "script", "arguments": {"text": format!("exportlayout\n{}\n", out("h.dxf"))}}));
    assert!(r.to_string().contains("automation filesystem access"), "{r}");
    let written: Vec<_> = std::fs::read_dir(&outside).unwrap().filter_map(Result::ok).map(|e| e.file_name()).collect();
    assert!(written.is_empty(), "nothing is written outside the roots: {written:?}");
}

/// #3643: headless, each command-line request reports the lines it printed, also when the command
/// history is trimmed from the front meanwhile.
#[test]
fn headless_output_survives_the_history_trim() {
    // Echo lines until the next one trims the history: grow it to its first trim, then back up to
    // the length it had just before it.
    fn fill(h: &mut Headless) {
        let mut top = 0;
        loop {
            let len = h.session.log.len();
            h.session.echo("filler");
            if h.session.log.len() < len {
                break;
            }
            top = h.session.log.len();
        }
        while h.session.log.len() < top {
            h.session.echo("filler");
        }
    }
    // The `y` lines a request reports; it reports nothing from before it.
    fn ys(h: &mut Headless, method: &str, params: Value) -> usize {
        let r = crate::Backend::call(h, method, params).unwrap();
        let out = r["output"].as_array().cloned().unwrap_or_default();
        assert!(!out.contains(&json!("filler")), "{method}: {r}");
        out.iter().filter(|l| *l == "y").count()
    }
    let mut h = Headless::default();
    let lines = "(repeat 20 (princ \"y\") (terpri))";
    fill(&mut h);
    assert_eq!(ys(&mut h, "cmdline.script", json!({"text": format!("{lines}\n")})), 20);
    fill(&mut h);
    assert_eq!(ys(&mut h, "cmdline.input", json!({"text": lines})), 20);
    // Enter repeats a LISP command that prints them.
    ys(&mut h, "cmdline.input", json!({"text": format!("(defun c:ys () {lines} (princ))")}));
    ys(&mut h, "cmdline.input", json!({"text": "ys"}));
    fill(&mut h);
    assert_eq!(ys(&mut h, "cmdline.key", json!({"key": "enter"})), 20);
}

/// A line that is not valid UTF-8 gets a parse error and the session keeps serving.
#[test]
fn serve_survives_non_utf8_line() {
    let mut server = Server::new(Box::new(Headless::default()));
    // Blank lines stay silent and CRLF terminators are tolerated, as before.
    let mut input = b"\n\xff\xfe\r\n\r\n".to_vec();
    input.extend_from_slice(br#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#);
    input.extend_from_slice(b"\r\n");
    let mut out = Vec::new();
    let res = server.serve(&input[..], &mut out);
    assert!(res.is_ok(), "serve stopped: {res:?}");
    let text = String::from_utf8_lossy(&out).into_owned();
    // Every output line must be a reply: no empty lines for blank input.
    assert!(text.ends_with('\n') && text.lines().all(|l| !l.is_empty()), "empty output line: {text:?}");
    let replies: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).expect("reply is JSON")).collect();
    assert_eq!(replies.len(), 2, "output: {text}");
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], 7);
    assert!(replies[1].get("result").is_some() && replies[1].get("error").is_none(), "reply: {}", replies[1]);

    // A bad byte inside an otherwise valid JSON string is still a parse error: the request is
    // never run with altered text, and the session keeps serving.
    let mut input = b"{\"jsonrpc\":\"2.0\",\"id\":\"a\xe9b\",\"method\":\"ping\"}\n".to_vec();
    input.extend_from_slice(br#"{"jsonrpc":"2.0","id":8,"method":"ping"}"#);
    input.push(b'\n');
    let mut out = Vec::new();
    let res = server.serve(&input[..], &mut out);
    assert!(res.is_ok(), "serve stopped: {res:?}");
    let text = String::from_utf8_lossy(&out).into_owned();
    let replies: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).expect("reply is JSON")).collect();
    assert_eq!(replies.len(), 2, "output: {text}");
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert!(replies[0]["id"].is_null());
    assert_eq!(replies[1]["id"], 8);
    assert!(replies[1].get("result").is_some() && replies[1].get("error").is_none());
}

/// Install the real file formats for a headless test (the app installs them; a unit test must).
fn install_io() {
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
        write: |d, n| cadcraft_io::write(d, n).map_err(|e| e.to_string()),
        plot: None,
    });
    cadcraft_engine::cmd::file::set_write_as(|d, n, o| {
        cadcraft_io::write_with(d, n, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
    });
}

/// #4583: an agent can open a locked file, but must explicitly opt in to replacing it.
#[test]
fn open_warns_and_saving_over_another_apps_lock_requires_overwrite() {
    install_io();
    let dir = std::env::temp_dir().join(format!("cc-mcp-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Locked.dxf");
    std::fs::write(&file, cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap()).unwrap();
    let path = file.to_string_lossy().to_string();
    let mut s = Server::new(Box::new(Headless::default()));

    // No lock: no warning.
    let r = tool(&mut s, "open", json!({"path": path}));
    assert!(r["warnings"].as_array().unwrap().is_empty(), "{r}");

    // A fresh lock by another instance.
    let lock = dir.join(".Locked.dxf.cadcraft-lock");
    let opened = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    std::fs::write(&lock, serde_json::to_vec(&json!({"user": "anna", "host": "WS1", "instance": "9-other", "opened": opened})).unwrap()).unwrap();
    let r = tool(&mut s, "open", json!({"path": path}));
    let w = r["warnings"].as_array().unwrap();
    assert!(w.iter().any(|x| x.as_str().unwrap().contains("open in CADCraft by anna on WS1")), "{r}");
    let before = std::fs::read(&file).unwrap();
    tool(&mut s, "execute", json!({"command": "line", "params": {"points": [[0, 0], [1, 2]]}}));
    for (name, arguments) in [
        ("save", json!({})),
        ("save", json!({"path": path, "overwrite": false})),
        ("execute", json!({"command": "saveas", "params": {"path": path}})),
        ("execute", json!({"command": "qsave"})),
    ] {
        let r = call(&mut s, 9, "tools/call", json!({"name": name, "arguments": arguments}));
        assert_eq!(r["result"]["isError"], true, "{r}");
        let message = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(message.contains("anna on WS1") && message.contains("overwrite"), "{message}");
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
    let r = tool(&mut s, "save", json!({"overwrite": true}));
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("anna on WS1")), "{r}");
    assert_ne!(std::fs::read(&file).unwrap(), before);
    // Both reasons for refusing the next save must reach the caller.
    std::fs::write(&file, b"saved elsewhere").unwrap();
    let r = call(&mut s, 10, "tools/call", json!({"name": "save", "arguments": {}}));
    assert_eq!(r["result"]["isError"], true, "{r}");
    let message = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.contains("changed on disk") && message.contains("anna on WS1"), "{message}");
    assert_eq!(std::fs::read(&file).unwrap(), b"saved elsewhere");
    // Save As to a free path is still possible. The lock also protects a different target.
    let copy = dir.join("Copy.dxf");
    tool(&mut s, "save", json!({"path": copy}));
    assert!(copy.exists());
    let r = call(&mut s, 11, "tools/call", json!({"name": "save", "arguments": {"path": path}}));
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert_eq!(std::fs::read(&file).unwrap(), b"saved elsewhere");
    tool(&mut s, "execute", json!({"command": "saveas", "params": {"path": path, "overwrite": true}}));
    let saved = std::fs::read(&file).unwrap();
    assert_eq!(cadcraft_io::read(&saved, "Locked.dxf").unwrap().model.len(), 1);
    assert!(lock.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #4579: the save tool takes the Save As options with a path, advertises them, and refuses them
/// without a path instead of silently saving in the drawing's own version.
#[test]
fn save_takes_a_version_with_a_path() {
    install_io();
    let dir = std::env::temp_dir().join(format!("cc-mcp-savever-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("V.dxf");
    std::fs::write(&file, cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap()).unwrap();
    let mut s = Server::new(Box::new(Headless::default()));
    let tools = call(&mut s, 1, "tools/list", json!({}));
    let save = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "save").unwrap();
    assert!(save["inputSchema"]["properties"].get("version").is_some(), "{save}");
    tool(&mut s, "open", json!({"path": file.to_string_lossy()}));
    let text_year = dir.join("TextYear.dxf");
    let r = tool(&mut s, "save", json!({"path": text_year.to_string_lossy(), "version": "2013"}));
    assert_eq!(r["version"], "2013", "{r}");
    let out = dir.join("V2000.dxf");
    let r = tool(&mut s, "save", json!({"path": out.to_string_lossy(), "version": 2000}));
    assert_eq!(r["version"], "2000", "{r}");
    let bytes = std::fs::read_to_string(&out).unwrap();
    assert!(bytes.contains("AC1015"), "R2000 DXF: {}", &bytes[..bytes.len().min(200)]);
    // Without a path the Save As options are refused, not silently dropped.
    let r = call(&mut s, 7, "tools/call", json!({"name": "save", "arguments": {"version": 2000}}));
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("need a `path`"), "{r}");
    // An explicitly invalid destination must never fall back to saving the active file.
    tool(&mut s, "execute", json!({"command": "line", "params": {"points": [[1, 2], [3, 4]]}}));
    let r = call(&mut s, 8, "tools/call", json!({"name": "save", "arguments": {"path": null, "version": 2000}}));
    assert_eq!(r["result"]["isError"], true, "{r}");
    let r = call(&mut s, 9, "tools/call", json!({"name": "save", "arguments": {"path": null, "overwrite": true}}));
    assert_eq!(r["result"]["isError"], true, "{r}");
    let r =
        call(&mut s, 10, "tools/call", json!({"name": "execute", "arguments": {"command": "qsave", "params": {"path": null, "overwrite": true}}}));
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), bytes);
    // Omitting the path deliberately still saves in place.
    tool(&mut s, "save", json!({"overwrite": true, "version": null}));
    assert_ne!(std::fs::read_to_string(&out).unwrap(), bytes);
    let _ = std::fs::remove_dir_all(&dir);
}
