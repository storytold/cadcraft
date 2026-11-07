//! Tool Sets of your own: extra Tool Sets tabs read from `.json` files in the `toolsets` folder of
//! the support folder (`<settings>/support/toolsets`, next to `acad.lsp`). Each tool is a button
//! that submits command-line text, as if typed: a command, a LISP command (`PIDVALV`) or a LISP
//! expression (`(my:tool "GATE")`). A tool can show a block of the current drawing as its icon,
//! drawn from the block definition, so a symbol library needs no image files.
//!
//! ```json
//! { "name": "P&ID",
//!   "groups": [ { "name": "Valves",
//!                 "tools": [ { "label": "Gate valve", "input": "(pid:tool \"VLV_GATE\")",
//!                              "block": ["PIP_VLV_GATE", "ISA_VLV_GATE"] } ] } ] }
//! ```
//!
//! `block` is a block name or a list of them; the first one the drawing defines is drawn. A tool
//! without one (or whose blocks the drawing lacks) shows its label. Files are read when the Tool
//! Sets first show and again with `ui.toolsets.reload`. Every size is capped: the files are user
//! input. Nothing here touches the file system on the web.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_color::Rgb;
use cadcraft_doc::EntityKind;
use cadcraft_geom::Vec2;
use cadcraft_render::DisplayList;
use egui::{Rect, Sense, Stroke, pos2, vec2};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::CadApp;
use crate::canvas::Xf;
use crate::theme::Tokens;

/// The folder, under the support folder, the tool set files are read from.
pub const FOLDER: &str = "toolsets";
/// Most tool set files read.
const MAX_FILES: usize = 16;
/// Largest tool set file read (bytes).
const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Most groups in a tool set, and tools in a group.
const MAX_GROUPS: usize = 32;
const MAX_TOOLS: usize = 128;
/// Longest name, label and command-line input kept (characters).
const MAX_NAME: usize = 40;
const MAX_INPUT: usize = 1024;
/// Most block names a tool lists.
const MAX_BLOCKS: usize = 8;
/// Most lines one tool submits.
const MAX_LINES: usize = 16;
/// Side of a tool button (points), and how many fit a row.
const TILE: f32 = 46.0;

/// One user tab of the Tool Sets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolSet {
    pub name: String,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub name: String,
    pub tools: Vec<Tool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tool {
    pub label: String,
    /// Command-line text submitted when the tool is clicked; lines are submitted one by one.
    pub input: String,
    /// Blocks to draw as the icon; the first one the drawing defines is used.
    pub blocks: Vec<String>,
}

/// The tool sets read, where from, and the block icons built for the current drawing.
#[derive(Default)]
pub struct Store {
    pub sets: Vec<ToolSet>,
    /// Problems found reading the files (shown once on the command line).
    pub errors: Vec<String>,
    /// The folder the sets were read from (`None`: not read yet).
    loaded_from: Option<Option<PathBuf>>,
    /// Block icons by (drawing uid, revision, block name).
    icons: HashMap<(u64, u64, String), Option<Arc<DisplayList>>>,
}

// ---------------------------------------------------------------- file format

#[derive(Deserialize)]
struct FileSet {
    #[serde(default)]
    name: String,
    #[serde(default)]
    groups: Vec<FileGroup>,
}

#[derive(Deserialize)]
struct FileGroup {
    #[serde(default)]
    name: String,
    #[serde(default)]
    tools: Vec<FileTool>,
}

#[derive(Deserialize)]
struct FileTool {
    #[serde(default)]
    label: String,
    #[serde(default)]
    input: String,
    #[serde(default)]
    block: Option<Value>,
}

fn clip(s: &str, n: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control() || *c == '\n').take(n).collect()
}

/// Parse one tool set file. Unknown fields are ignored; sizes are capped; a set without a name
/// or without tools is refused.
pub fn parse(text: &str) -> Result<ToolSet, String> {
    let f: FileSet = serde_json::from_str(text).map_err(|e| format!("not a tool set: {e}"))?;
    let name = clip(&f.name, MAX_NAME).replace('\n', " ");
    if name.is_empty() {
        return Err("the tool set has no \"name\"".into());
    }
    let mut groups = Vec::new();
    for g in f.groups.into_iter().take(MAX_GROUPS) {
        let tools: Vec<Tool> = g
            .tools
            .into_iter()
            .take(MAX_TOOLS)
            .filter_map(|t| {
                let input = clip(&t.input, MAX_INPUT);
                if input.is_empty() {
                    return None;
                }
                let blocks = match t.block {
                    Some(Value::String(s)) => vec![s],
                    Some(Value::Array(a)) => a.into_iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
                    _ => Vec::new(),
                };
                let blocks = blocks.iter().map(|b| clip(b, 255).replace('\n', "")).filter(|b| !b.is_empty()).take(MAX_BLOCKS).collect();
                let label = clip(&t.label, MAX_NAME).replace('\n', " ");
                Some(Tool { label: if label.is_empty() { input.lines().next().unwrap_or_default().to_string() } else { label }, input, blocks })
            })
            .collect();
        if !tools.is_empty() {
            groups.push(Group { name: clip(&g.name, MAX_NAME).replace('\n', " "), tools });
        }
    }
    if groups.is_empty() {
        return Err(format!("the tool set \"{name}\" has no tools"));
    }
    Ok(ToolSet { name, groups })
}

/// Read the `.json` files of `dir`, in name order. Built-in tab names and repeated names are
/// refused.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_dir(dir: &Path) -> (Vec<ToolSet>, Vec<String>) {
    let mut sets: Vec<ToolSet> = Vec::new();
    let mut errors = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return (sets, errors) };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) && p.is_file())
        .collect();
    files.sort();
    if files.len() > MAX_FILES {
        errors.push(format!("Tool Sets: only the first {MAX_FILES} files of {} are read", dir.display()));
        files.truncate(MAX_FILES);
    }
    for p in files {
        let shown = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = match std::fs::metadata(&p) {
            Ok(m) if m.len() > MAX_FILE_BYTES => {
                errors.push(format!("Tool Sets: {shown} is larger than {} KB", MAX_FILE_BYTES / 1024));
                continue;
            }
            Ok(_) => match std::fs::read(&p) {
                Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                Err(e) => {
                    errors.push(format!("Tool Sets: {shown}: {e}"));
                    continue;
                }
            },
            Err(e) => {
                errors.push(format!("Tool Sets: {shown}: {e}"));
                continue;
            }
        };
        match parse(&text) {
            Ok(s) if BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(&s.name)) || sets.iter().any(|o| o.name.eq_ignore_ascii_case(&s.name)) => {
                errors.push(format!("Tool Sets: {shown}: the name \"{}\" is already used", s.name));
            }
            Ok(s) => sets.push(s),
            Err(e) => errors.push(format!("Tool Sets: {shown}: {e}")),
        }
    }
    (sets, errors)
}

#[cfg(target_arch = "wasm32")]
pub fn load_dir(_dir: &Path) -> (Vec<ToolSet>, Vec<String>) {
    (Vec::new(), Vec::new())
}

/// The built-in tabs, which user sets may not replace.
pub const BUILT_IN: [&str; 2] = ["Drafting", "Modeling"];

impl Store {
    /// Read the sets from `support/toolsets` unless they were read from there already.
    pub fn ensure(&mut self, support: Option<&Path>) {
        let dir = support.map(|s| s.join(FOLDER));
        if self.loaded_from.as_ref() == Some(&dir) {
            return;
        }
        let (sets, errors) = dir.as_deref().map(load_dir).unwrap_or_default();
        self.sets = sets;
        self.errors = errors;
        self.loaded_from = Some(dir);
        self.icons.clear();
    }

    /// Forget what was read, so the next frame reads the files again.
    pub fn reload(&mut self) {
        self.loaded_from = None;
    }

    pub fn get(&self, name: &str) -> Option<&ToolSet> {
        self.sets.iter().find(|s| s.name == name)
    }
}

/// `ui.toolsets.reload`: read the tool set files again → `{toolsets: [names], errors}`.
pub fn reload(app: &mut CadApp) -> Result<Value, String> {
    app.user_toolsets.reload();
    let support = app.session.lisp_support_dir().map(Path::to_path_buf);
    app.user_toolsets.ensure(support.as_deref());
    report_errors(app);
    let names: Vec<&str> = app.user_toolsets.sets.iter().map(|s| s.name.as_str()).collect();
    Ok(json!({ "toolsets": names, "folder": support.map(|s| s.join(FOLDER).display().to_string()) }))
}

/// Echo reading problems once.
pub fn report_errors(app: &mut CadApp) {
    for e in std::mem::take(&mut app.user_toolsets.errors) {
        app.session.echo(e);
    }
}

/// Submit a tool's input: cancel what is running, then each line as typed.
pub fn run_tool(app: &mut CadApp, input: &str) {
    app.cmd.buffer.clear();
    if app.session.prompting() {
        app.session.cancel();
    }
    for line in input.lines().take(MAX_LINES) {
        let _ = app.cmdline(line);
    }
}

// ---------------------------------------------------------------- icons

/// The icon of `tool` for the current drawing: the first listed block it defines.
fn icon(app: &mut CadApp, tool: &Tool) -> Option<Arc<DisplayList>> {
    let st = app.session.state().ok()?;
    let name = tool.blocks.iter().find(|b| st.doc.block(b).is_some())?;
    let key = (st.uid, st.revision, name.to_ascii_uppercase());
    if let Some(v) = app.user_toolsets.icons.get(&key) {
        return v.clone();
    }
    if app.user_toolsets.icons.len() > 4096 {
        app.user_toolsets.icons.clear();
    }
    let built = st.doc.block(name).map(|b| {
        // What an inserted block shows: no attribute definitions, nothing on layers that are off.
        let ents: Vec<_> =
            b.entities.iter().map(|e| e.as_ref()).filter(|e| !matches!(e.kind, EntityKind::AttDef(_)) && st.doc.is_visible(e)).collect();
        let rough = cadcraft_render::build_entities(&st.doc, ents.iter().copied(), &cadcraft_render::Options::default());
        let size = rough.bounds.width().max(rough.bounds.height());
        let opts = cadcraft_render::Options { tolerance: (size / 120.0).max(1e-9), ..Default::default() };
        Arc::new(if rough.bounds.is_empty() { rough } else { cadcraft_render::build_entities(&st.doc, ents.iter().copied(), &opts) })
    });
    let built = built.filter(|l| !l.bounds.is_empty() && !l.prims.is_empty());
    app.user_toolsets.icons.insert(key, built.clone());
    built
}

/// One tool button: the block drawn fitted into the tile, or its label.
fn tool_button(ui: &mut egui::Ui, list: Option<&DisplayList>, tool: &Tool, id: egui::Id) -> egui::Response {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(TILE, TILE), Sense::hover());
    let resp = ui.interact(rect, id, Sense::click());
    let p = ui.painter_at(rect);
    let fill = if resp.hovered() { t.control } else { t.panel };
    p.rect_filled(rect.shrink(1.0), 4.0, fill);
    if resp.hovered() {
        p.rect_stroke(rect.shrink(1.0), 4.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    }
    match list {
        Some(l) => {
            let b = l.bounds;
            let inner = rect.shrink(8.0);
            let (w, h) = (b.width().max(1e-9), b.height().max(1e-9));
            let scale = (f64::from(inner.width()) / w).min(f64::from(inner.height()) / h);
            let xf = Xf { rect, center: Vec2::new((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0), scale, twist: 0.0 };
            crate::canvas::draw_list(&p, &xf, l, Rgb(fill.r(), fill.g(), fill.b()), false);
        }
        None => {
            let short: String = tool.label.chars().take(10).collect();
            p.text(rect.center(), egui::Align2::CENTER_CENTER, short, egui::FontId::proportional(9.5), t.text);
        }
    }
    crate::icons::describe_control(ui, &resp, &tool.label, None, false);
    resp.on_hover_text(&tool.label)
}

/// The body of a user tab: its groups, collapsible like the built-in ones, tools in rows.
/// Returns the input of the tool clicked.
pub fn body(app: &mut CadApp, ui: &mut egui::Ui, set_name: &str) -> Option<String> {
    let t = Tokens::get();
    let set = app.user_toolsets.get(set_name)?.clone();
    let mut clicked = None;
    let mut toggle = None;
    for (gi, g) in set.groups.iter().enumerate() {
        let key = format!("{set_name}/{}", g.name);
        let collapsed = app.ui.collapsed_groups.contains(&key);
        let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        let pp = ui.painter();
        crate::icons::paint(
            pp,
            Rect::from_center_size(pos2(hr.left() + 11.0, hr.center().y), vec2(11.0, 11.0)),
            if collapsed { crate::icons::Icon::ChevronRight } else { crate::icons::Icon::ChevronDown },
            false,
        );
        pp.text(pos2(hr.left() + 22.0, hr.center().y), egui::Align2::LEFT_CENTER, &g.name, egui::FontId::proportional(12.5), t.text);
        crate::icons::describe_control(ui, &hresp, &g.name, Some(!collapsed), false);
        if hresp.clicked() {
            toggle = Some(key);
        }
        if !collapsed {
            ui.add_space(2.0);
            let per_row = (((ui.available_width() - 12.0) / (TILE + 2.0)).floor() as usize).max(1);
            for (ri, row) in g.tools.chunks(per_row).enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                    for (ti, tool) in row.iter().enumerate() {
                        let list = icon(app, tool);
                        let id = ui.scope_id().with(("user_tool", set_name, gi, ri, ti));
                        if tool_button(ui, list.as_deref(), tool, id).clicked() {
                            clicked = Some(tool.input.clone());
                        }
                    }
                });
                ui.add_space(2.0);
            }
            ui.add_space(4.0);
        }
        let (sr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(sr.x_range().shrink(6.0), sr.center().y, Stroke::new(1.0, t.border));
    }
    if let Some(k) = toggle {
        if let Some(i) = app.ui.collapsed_groups.iter().position(|x| *x == k) {
            app.ui.collapsed_groups.remove(i);
        } else {
            app.ui.collapsed_groups.push(k);
        }
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_set_and_its_blocks() {
        let s = parse(
            r#"{"name":"P&ID","groups":[{"name":"Valves","tools":[
                {"label":"Gate","input":"(pid:tool \"VLV_GATE\")","block":["PIP_VLV_GATE","ISA_VLV_GATE"]},
                {"input":"PIDINST","block":"PIP_INST_FIELD"},
                {"label":"nothing to run"}]}]}"#,
        )
        .unwrap();
        assert_eq!(s.name, "P&ID");
        assert_eq!(s.groups.len(), 1);
        let tools = &s.groups[0].tools;
        assert_eq!(tools.len(), 2, "a tool without input is dropped");
        assert_eq!(tools[0].blocks, ["PIP_VLV_GATE", "ISA_VLV_GATE"]);
        assert_eq!(tools[1].label, "PIDINST", "a tool without a label is labelled by its input");
        assert_eq!(tools[1].blocks, ["PIP_INST_FIELD"]);
    }

    #[test]
    fn refuses_sets_without_name_or_tools_and_never_panics() {
        assert!(parse("{}").is_err());
        assert!(parse(r#"{"name":"X","groups":[]}"#).is_err());
        assert!(parse(r#"{"name":"X","groups":[{"name":"G","tools":[]}]}"#).is_err());
        for hostile in ["", "[", "null", "1e999", r#"{"name":1}"#, r#"{"name":"X","groups":{"a":1}}"#, "\u{0}"] {
            let _ = parse(hostile);
        }
    }

    #[test]
    fn caps_sizes() {
        let tools: Vec<String> =
            (0..500).map(|_| format!(r#"{{"label":"{}","input":"LINE","block":[{}]}}"#, "L".repeat(500), r#""B","#.repeat(40) + r#""B""#)).collect();
        let text = format!(r#"{{"name":"{}","groups":[{{"name":"G","tools":[{}]}}]}}"#, "N".repeat(500), tools.join(","));
        let s = parse(&text).unwrap();
        assert_eq!(s.name.chars().count(), MAX_NAME);
        assert_eq!(s.groups[0].tools.len(), MAX_TOOLS);
        assert_eq!(s.groups[0].tools[0].label.chars().count(), MAX_NAME);
        assert_eq!(s.groups[0].tools[0].blocks.len(), MAX_BLOCKS);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn loads_json_files_in_order_and_refuses_built_in_or_repeated_names() {
        let dir = std::env::temp_dir().join(format!("cc-toolsets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let set = |n: &str| format!(r#"{{"name":"{n}","groups":[{{"name":"G","tools":[{{"input":"LINE"}}]}}]}}"#);
        std::fs::write(dir.join("b.json"), set("Second")).unwrap();
        std::fs::write(dir.join("a.json"), set("First")).unwrap();
        std::fs::write(dir.join("c.json"), set("drafting")).unwrap();
        std::fs::write(dir.join("d.json"), set("first")).unwrap();
        std::fs::write(dir.join("e.json"), "not json").unwrap();
        std::fs::write(dir.join("f.txt"), set("Ignored")).unwrap();
        let (sets, errors) = load_dir(&dir);
        let names: Vec<&str> = sets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["First", "Second"]);
        assert_eq!(errors.len(), 3, "{errors:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tool_submits_its_lines_as_typed_and_cancels_a_running_command() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.cmdline("line");
        assert!(app.session.prompting());
        run_tool(&mut app, "circle 0,0 5\ncircle 10,0 2");
        let st = app.session.state().unwrap();
        let circles = st.doc.model.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count();
        assert_eq!(circles, 2);
        assert!(!app.session.prompting());
    }

    #[test]
    fn a_missing_folder_reads_nothing() {
        let mut store = Store::default();
        store.ensure(Some(Path::new("/nonexistent/cadcraft-support")));
        assert!(store.sets.is_empty() && store.errors.is_empty());
        store.ensure(None);
        assert!(store.sets.is_empty());
    }
}
