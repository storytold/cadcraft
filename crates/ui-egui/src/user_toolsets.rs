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
#[cfg(not(target_arch = "wasm32"))]
const MAX_FILES: usize = 16;
/// Largest tool set file read (bytes).
#[cfg(not(target_arch = "wasm32"))]
const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Most groups in a tool set, and tools in a group.
const MAX_GROUPS: usize = 32;
const MAX_TOOLS: usize = 128;
/// Longest name, label and command-line input kept (characters). The workspace refuses a saved
/// tab name longer than `MAX_NAME`.
pub const MAX_NAME: usize = 40;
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
    /// Shared so the tab body can hold one without copying it every frame.
    pub sets: Vec<Arc<ToolSet>>,
    /// Problems found reading the files (shown once on the command line).
    pub errors: Vec<String>,
    /// The folder the sets were read from (`None`: not read yet).
    loaded_from: Option<Option<PathBuf>>,
    /// The drawing (uid, revision) the icons were built for; another one empties `icons`.
    icons_for: Option<(u64, u64)>,
    /// Block icons of that drawing by block name (upper case).
    icons: HashMap<String, Option<Arc<DisplayList>>>,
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
    // Controls go first, so a name such as "\u{0} \u{0}" ends up empty and is refused, not kept
    // as a blank name the workspace would refuse to save.
    let kept: String = s.chars().filter(|c| !c.is_control() || *c == '\n').collect();
    kept.trim().chars().take(n).collect()
}

/// A tool's input as written, without control characters other than line breaks and capped at
/// `n` characters: leading and trailing spaces and empty lines are kept, since an empty line or a
/// space is Enter at a prompt (`LINE` ends with one).
fn clip_input(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n').take(n).collect()
}

/// Parse one tool set file. Unknown fields are ignored; sizes are capped; a set without a name
/// or without tools is refused.
pub fn parse(text: &str) -> Result<ToolSet, String> {
    // Notepad and PowerShell 5 (`Out-File -Encoding utf8`) start UTF-8 files with a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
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
                let input = clip_input(&t.input, MAX_INPUT);
                if input.trim().is_empty() {
                    return None;
                }
                let blocks = match t.block {
                    Some(Value::String(s)) => vec![s],
                    Some(Value::Array(a)) => a.into_iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
                    _ => Vec::new(),
                };
                let blocks = blocks.iter().map(|b| clip(b, 255).replace('\n', "")).filter(|b| !b.is_empty()).take(MAX_BLOCKS).collect();
                let label = clip(&t.label, MAX_NAME).replace('\n', " ");
                let label = if label.is_empty() { clip(input.lines().find(|l| !l.trim().is_empty()).unwrap_or_default(), MAX_NAME) } else { label };
                Some(Tool { label, input, blocks })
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
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        // No toolsets folder is the usual case: nothing to say.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (sets, errors),
        Err(e) => {
            errors.push(format!("Tool Sets: {}: {e}", dir.display()));
            return (sets, errors);
        }
    };
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in rd {
        let p = match entry {
            Ok(e) => e.path(),
            Err(e) => {
                errors.push(format!("Tool Sets: {}: {e}", dir.display()));
                continue;
            }
        };
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) {
            continue;
        }
        // Followed like the file read below: a link to a tool set is read, a broken one reported.
        match std::fs::metadata(&p) {
            Ok(m) if m.is_file() => files.push(p),
            Ok(_) => {}
            Err(e) => {
                let shown = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                errors.push(format!("Tool Sets: {shown}: {e}"));
            }
        }
    }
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
            Ok(_) => match read_capped(&p) {
                Ok(Some(b)) => String::from_utf8_lossy(&b).into_owned(),
                Ok(None) => {
                    errors.push(format!("Tool Sets: {shown} is larger than {} KB", MAX_FILE_BYTES / 1024));
                    continue;
                }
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

/// The bytes of `path`, or `None` when it holds more than [`MAX_FILE_BYTES`] (it may have grown
/// since its size was checked).
#[cfg(not(target_arch = "wasm32"))]
fn read_capped(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= MAX_FILE_BYTES).then_some(bytes))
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
        self.sets = sets.into_iter().map(Arc::new).collect();
        self.errors = errors;
        self.loaded_from = Some(dir);
        self.icons.clear();
        self.icons_for = None;
    }

    /// Forget what was read, so the next frame reads the files again.
    pub fn reload(&mut self) {
        self.loaded_from = None;
    }

    pub fn get(&self, name: &str) -> Option<Arc<ToolSet>> {
        self.sets.iter().find(|s| s.name == name).cloned()
    }
}

/// `ui.toolsets.reload`: read the tool set files again → `{toolsets: [names], folder}`; problems
/// are echoed on the command line.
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

/// Submit a tool's input: cancel what is running, then each line as typed. A refused line is
/// echoed and stops the tool, so the lines after it never answer a prompt they were not written for.
pub fn run_tool(app: &mut CadApp, input: &str) {
    app.cmd.buffer.clear();
    // A LISP routine that yielded for a frame is not prompting but still running: stop it too.
    // When idle, nothing is cancelled, so the selection a tool may act on is kept.
    if app.session.prompting() || app.session.lisp_running() {
        app.session.cancel();
    }
    for line in input.lines().take(MAX_LINES) {
        if app.cmdline(line).is_some() {
            break;
        }
    }
}

// ---------------------------------------------------------------- icons

/// The icon of `tool` for the current drawing: the first listed block it defines.
fn icon(app: &mut CadApp, tool: &Tool) -> Option<Arc<DisplayList>> {
    let st = app.session.state().ok()?;
    let name = tool.blocks.iter().find(|b| st.doc.block(b).is_some())?;
    // Icons are kept for one drawing revision: an edit or another drawing builds them again, and
    // the old ones go.
    let drawing = (st.uid, st.revision);
    if app.user_toolsets.icons_for != Some(drawing) {
        app.user_toolsets.icons.clear();
        app.user_toolsets.icons_for = Some(drawing);
    }
    let key = name.to_ascii_uppercase();
    if let Some(v) = app.user_toolsets.icons.get(&key) {
        return v.clone();
    }
    let built = st.doc.block(name).map(|b| {
        // What an inserted block shows: nothing on layers that are off, and of the attribute
        // definitions only the visible constant ones, drawn with their value (as the renderer
        // draws them in a nested insert).
        // Each in its place in the block, so a wipeout after a constant still covers it.
        let ents: Vec<std::borrow::Cow<'_, cadcraft_doc::Entity>> = b
            .entities
            .iter()
            .filter(|e| st.doc.is_visible(e))
            .filter_map(|e| match &e.kind {
                EntityKind::AttDef(a) if a.constant && !a.invisible => {
                    let mut c = e.as_ref().clone();
                    c.kind = a.multiline_text().map(EntityKind::MText).unwrap_or_else(|| EntityKind::Text(a.text.clone()));
                    Some(std::borrow::Cow::Owned(c))
                }
                EntityKind::AttDef(_) => None,
                _ => Some(std::borrow::Cow::Borrowed(e.as_ref())),
            })
            .collect();
        let rough = cadcraft_render::build_entities(&st.doc, ents.iter().map(|e| e.as_ref()), &cadcraft_render::Options::default());
        let size = rough.bounds.width().max(rough.bounds.height());
        let opts = cadcraft_render::Options { tolerance: (size / 120.0).max(1e-9), ..Default::default() };
        Arc::new(if rough.bounds.is_empty() { rough } else { cadcraft_render::build_entities(&st.doc, ents.iter().map(|e| e.as_ref()), &opts) })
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
    let set = app.user_toolsets.get(set_name)?;
    let mut clicked = None;
    let mut toggle = None;
    for (gi, g) in set.groups.iter().enumerate() {
        let key = group_key(set_name, &g.name);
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
            make_room_for_collapsed(app);
            app.ui.collapsed_groups.push(k);
        }
    }
    clicked
}

/// Most collapsed groups the workspace keeps (`apps/cadcraft/src/workspace.rs` refuses to save
/// more), built-in and user groups together.
pub const MAX_COLLAPSED: usize = 64;

/// Longest collapsed-group key the workspace keeps (bytes; `apps/cadcraft/src/workspace.rs`
/// refuses to save a longer one).
pub const MAX_COLLAPSED_KEY_BYTES: usize = 256;

/// The collapsed-group key of a user group: `set/group`, with `%` and `/` in the names written
/// `%25` and `%2F` so that no two pairs share a key (`A/B` + `C` and `A` + `B/C`). A key longer
/// than [`MAX_COLLAPSED_KEY_BYTES`] (names are capped in characters, and four-byte characters
/// make long keys) keeps its start, cut at a character boundary, and ends in `#` and a 64-bit
/// FNV-1a hash of both full names, so long names that share a start still differ. The key always
/// holds a `/`, which tells it from a built-in group's.
fn group_key(set: &str, group: &str) -> String {
    let esc = |s: &str| s.replace('%', "%25").replace('/', "%2F");
    let key = format!("{}/{}", esc(set), esc(group));
    if key.len() <= MAX_COLLAPSED_KEY_BYTES {
        return key;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in set.bytes().chain([0]).chain(group.bytes()) {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    let tail = format!("#{hash:016x}");
    let mut end = MAX_COLLAPSED_KEY_BYTES - tail.len();
    while !key.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{tail}", &key[..end])
}

/// Before a group is collapsed, when the list is full: forget one collapsed user group, the
/// oldest whose tool set or group is not loaded now, else the oldest one. Nothing is forgotten
/// while there is room, so a group of a file that could not be read on one reload is still
/// collapsed when the file is back. Built-in groups are never dropped.
pub(crate) fn make_room_for_collapsed(app: &mut CadApp) {
    if app.ui.collapsed_groups.len() < MAX_COLLAPSED {
        return;
    }
    let sets = &app.user_toolsets.sets;
    let alive = |key: &str| sets.iter().any(|s| s.groups.iter().any(|g| key == group_key(&s.name, &g.name)));
    let keys = &app.ui.collapsed_groups;
    let gone = keys.iter().position(|k| k.contains('/') && !alive(k));
    if let Some(i) = gone.or_else(|| keys.iter().position(|k| k.contains('/'))) {
        app.ui.collapsed_groups.remove(i);
    }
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

    #[test]
    fn reads_a_file_that_starts_with_a_byte_order_mark() {
        let s = parse("\u{feff}{\"name\":\"P&ID\",\"groups\":[{\"name\":\"G\",\"tools\":[{\"input\":\"LINE\"}]}]}").unwrap();
        assert_eq!(s.name, "P&ID");
    }

    /// A folder of its own under the temporary folder, removed when the test ends, pass or fail.
    #[cfg(not(target_arch = "wasm32"))]
    struct TempDir(PathBuf);

    #[cfg(not(target_arch = "wasm32"))]
    impl TempDir {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!("cc-toolsets-{tag}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn loads_json_files_in_order_and_refuses_built_in_or_repeated_names() {
        let tmp = TempDir::new("load");
        let dir = &tmp.0;
        let set = |n: &str| format!(r#"{{"name":"{n}","groups":[{{"name":"G","tools":[{{"input":"LINE"}}]}}]}}"#);
        std::fs::write(dir.join("b.json"), set("Second")).unwrap();
        std::fs::write(dir.join("a.json"), set("First")).unwrap();
        std::fs::write(dir.join("c.json"), set("drafting")).unwrap();
        std::fs::write(dir.join("d.json"), set("first")).unwrap();
        std::fs::write(dir.join("e.json"), "not json").unwrap();
        std::fs::write(dir.join("f.txt"), set("Ignored")).unwrap();
        let (sets, errors) = load_dir(dir);
        let names: Vec<&str> = sets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["First", "Second"]);
        assert_eq!(errors.len(), 3, "{errors:?}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_file_larger_than_the_cap_is_refused() {
        let tmp = TempDir::new("big");
        let pad = " ".repeat(MAX_FILE_BYTES as usize);
        std::fs::write(tmp.0.join("big.json"), format!(r#"{{"name":"Big","groups":[{{"name":"G","tools":[{{"input":"LINE"}}]}}]}}{pad}"#)).unwrap();
        let (sets, errors) = load_dir(&tmp.0);
        assert!(sets.is_empty());
        assert!(errors.iter().any(|e| e.contains("larger than")), "{errors:?}");
    }

    #[test]
    fn a_tool_runs_a_lisp_expression() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        run_tool(&mut app, r#"(command "circle" "0,0" "5")"#);
        let st = app.session.state().unwrap();
        let circles = st.doc.model.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count();
        assert_eq!(circles, 1);
    }

    fn set_with(name: &str, groups: &[&str]) -> Arc<ToolSet> {
        let tool = Tool { label: "L".into(), input: "LINE".into(), blocks: Vec::new() };
        Arc::new(ToolSet { name: name.into(), groups: groups.iter().map(|g| Group { name: (*g).into(), tools: vec![tool.clone()] }).collect() })
    }

    #[test]
    fn collapsing_forgets_gone_user_groups_and_never_passes_the_workspace_limit() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.user_toolsets.sets = vec![set_with("P&ID", &["Valves", "Pumps"])];
        app.ui.collapsed_groups = vec!["Draw".into(), "Old/Gone".into(), "P&ID/Pumps".into()];
        make_room_for_collapsed(&mut app);
        assert_eq!(
            app.ui.collapsed_groups,
            ["Draw", "Old/Gone", "P&ID/Pumps"],
            "with room, a set not read now (maybe for a moment) keeps its groups"
        );

        let mut full: Vec<String> = vec!["Draw".into(), "P&ID/Pumps".into(), "Old/Gone".into()];
        full.extend((0..MAX_COLLAPSED as u32 - 3).map(|i| format!("Older/G{i}")));
        app.ui.collapsed_groups = full;
        app.user_toolsets.sets = vec![set_with("P&ID", &["Pumps"]), set_with("Older", &["G0", "G1"])];
        make_room_for_collapsed(&mut app);
        assert!(!app.ui.collapsed_groups.iter().any(|k| k == "Old/Gone"), "when full, a group not loaded goes first");
        assert!(app.ui.collapsed_groups.iter().any(|k| k == "P&ID/Pumps"));

        let many: Vec<String> = (0..MAX_COLLAPSED as u32 - 1).map(|i| format!("G{i}")).collect();
        app.user_toolsets.sets = vec![set_with("P&ID", &many.iter().map(String::as_str).collect::<Vec<_>>())];
        app.ui.collapsed_groups = vec!["Draw".into()];
        app.ui.collapsed_groups.extend(many.iter().map(|g| format!("P&ID/{g}")));
        assert_eq!(app.ui.collapsed_groups.len(), MAX_COLLAPSED);
        make_room_for_collapsed(&mut app);
        assert_eq!(app.ui.collapsed_groups.len(), MAX_COLLAPSED - 1, "room is made for the next one");
        assert_eq!(app.ui.collapsed_groups[0], "Draw", "built-in groups stay");
        assert_eq!(app.ui.collapsed_groups[1], "P&ID/G1", "the oldest user group goes");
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
    fn a_tool_stops_at_the_first_refused_line() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        run_tool(&mut app, "circle 0,0 5\nnot-a-command-anywhere\ncircle 10,0 2");
        let st = app.session.state().unwrap();
        let circles = st.doc.model.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count();
        assert_eq!(circles, 1, "the line after the refused one does not run");
    }

    #[test]
    fn a_group_key_of_four_byte_names_fits_the_workspace() {
        let name = "\u{1F527}".repeat(MAX_NAME);
        let key = group_key(&name, &name);
        assert!(key.len() <= MAX_COLLAPSED_KEY_BYTES && key.starts_with(&name) && key.contains('/'));
        let other = format!("{}x", "\u{1F527}".repeat(MAX_NAME - 1));
        assert_ne!(key, group_key(&name, &other), "long names sharing a start still differ");
        assert_eq!(group_key("P&ID", "Valves"), "P&ID/Valves");
    }

    #[test]
    fn a_name_of_controls_and_spaces_is_refused() {
        assert!(parse("{\"name\":\"\\u0000 \\u0000\",\"groups\":[]}").is_err(), "a blank tool set name is refused");
        assert!(parse("{\"name\":\"\\u3000\",\"groups\":[]}").is_err(), "an ideographic space is blank too");
        let s = parse("{\"name\":\"\\u0007P&ID \",\"groups\":[{\"name\":\" \\u0007 \",\"tools\":[{\"input\":\"line\"}]}]}").unwrap();
        assert_eq!(s.name, "P&ID", "controls are dropped before trimming");
        assert_eq!(s.groups[0].name, "", "a group name of controls and spaces is empty, as a missing one");
    }

    #[test]
    fn a_slash_in_a_name_does_not_merge_two_groups() {
        assert_ne!(group_key("A/B", "C"), group_key("A", "B/C"));
        assert_ne!(group_key("A%2FB", "C"), group_key("A/B", "C"));
    }

    #[test]
    fn a_tool_input_keeps_its_trailing_enter() {
        let s =
            parse(r#"{"name":"S","groups":[{"name":"G","tools":[{"label":"L","input":"line 0,0 10,0\n\n"},{"label":"blank","input":"  \n "}]}]}"#)
                .unwrap();
        let tools = &s.groups[0].tools;
        assert_eq!(tools.len(), 1, "an input of spaces and line breaks runs nothing");
        assert_eq!(tools[0].input, "line 0,0 10,0\n\n");
        assert_eq!(tools[0].input.lines().collect::<Vec<_>>(), ["line 0,0 10,0", ""]);
    }

    #[test]
    fn a_refused_ui_command_stops_the_tool() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let mark = app.session.log_mark();
        run_tool(&mut app, "ui.dock\ncircle 0,0 5");
        let st = app.session.state().unwrap();
        assert!(!st.doc.model.iter().any(|e| matches!(e.kind, EntityKind::Circle(_))), "the circle after the refusal is not drawn");
        let shown = app.session.log_since(mark).to_vec();
        assert_eq!(shown.len(), 1, "the refusal is shown once: {shown:?}");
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
