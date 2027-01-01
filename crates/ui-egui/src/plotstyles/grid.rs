use cadcraft_color::{Color, aci_rgb};
use cadcraft_doc::{Drawing, Entity, EntityKind};
use craft::behavior::Proposal;
use craft::behavior::overlay::MinWidth;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show, ShowContainer as _, Sizing, Trigger};
use craft::ui::display::Text;
use craft::ui::popover::Popover;
use craft::ui::text::NumberField;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use super::{LINEWEIGHTS, set_temp, temp};
// Column widths are stored by egui and remain editable independently for CTB and STB.
const DEFAULT_WIDTHS: [f32; 7] = [150.0, 190.0, 125.0, 110.0, 190.0, 190.0, 90.0];
const MIN_WIDTH: f32 = 25.0;
const COLUMN_GAP: f32 = 8.0;
const CELL_PADDING: f32 = 7.0;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ColumnWidths {
    widths: [f32; 7],
    manual: [bool; 7],
}
impl Default for ColumnWidths {
    fn default() -> Self {
        Self { widths: DEFAULT_WIDTHS, manual: [false; 7] }
    }
}

fn column_state(ctx: &egui::Context, named: bool) -> (egui::Id, ColumnWidths) {
    let id = egui::Id::unique(if named { "pstyle_columns_stb" } else { "pstyle_columns_ctb" });
    let state = ctx.data_mut(|d| d.get_persisted::<ColumnWidths>(id)).unwrap_or_default();
    (id, state)
}

// Keep manual widths; automatic columns use measured content, without filling spare space.
fn displayed_widths(state: &ColumnWidths, count: usize, fitted: &[f32; 7]) -> [f32; 7] {
    let mut widths = state.widths;
    for i in 0..count {
        widths[i] = if state.manual[i] { state.widths[i] } else { fitted[i] }.max(MIN_WIDTH);
    }
    widths
}

fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), crate::theme::body(), egui::Color32::WHITE).size().x
}

// An ACI index is used only when an actual entity resolves to that exact index.
// RGB colours remain RGB: no nearest-index approximation.
pub(super) fn drawing_colors(d: &Drawing) -> (BTreeSet<u8>, BTreeSet<String>) {
    fn resolved(d: &Drawing, e: &Entity, inherited_layer: Option<&str>, inherited_block: Color) -> Color {
        let layer_name = if e.common.layer == "0" { inherited_layer.unwrap_or(&e.common.layer) } else { &e.common.layer };
        let layer_color = d.layer(layer_name).map(|l| l.color).unwrap_or(Color::Index(7));
        match e.common.color {
            Color::ByLayer => layer_color,
            Color::ByBlock => inherited_block,
            color => color,
        }
    }
    // What a block's attribute definitions say, read once per block for the whole scan: every
    // reference to the block needs it, and the block's other contents are not walked for it.
    struct BlockAtts<'d> {
        /// The common properties of each definition, by lower-case tag (the first one wins).
        defs: HashMap<String, &'d cadcraft_doc::Common>,
        /// The constant definitions: the entity, its tag and whether it is invisible.
        constants: Vec<(&'d Entity, &'d str, bool)>,
    }
    struct VisitState<'d> {
        used: BTreeSet<u8>,
        rgb: BTreeSet<String>,
        stack: Vec<String>,
        visited: HashMap<(String, String, String), usize>,
        atts: HashMap<String, Rc<BlockAtts<'d>>>,
    }
    impl<'d> VisitState<'d> {
        fn record(&mut self, color: Color) {
            match color {
                Color::Index(i) if i > 0 => {
                    self.used.insert(i);
                }
                Color::True(rgb) => {
                    self.rgb.insert(rgb.hex().to_ascii_uppercase());
                }
                _ => {}
            }
        }
        fn block_atts(&mut self, name: &str, block: &'d cadcraft_doc::Block) -> Rc<BlockAtts<'d>> {
            self.atts
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| {
                    let mut atts = BlockAtts { defs: HashMap::new(), constants: Vec::new() };
                    for child in block.entities.iter() {
                        if let EntityKind::AttDef(def) = &child.kind {
                            atts.defs.entry(def.tag.to_ascii_lowercase()).or_insert(&child.common);
                            if def.constant {
                                atts.constants.push((child, def.tag.as_str(), def.invisible));
                            }
                        }
                    }
                    Rc::new(atts)
                })
                .clone()
        }
        /// Whether the contents of block `name`, drawn with this layer and colour, are to be
        /// walked now: not inside itself, and not again for the same layer and colour unless
        /// reached nearer the top. When they are, the block is on the stack until [`Self::leave`].
        fn enter(&mut self, name: &str, layer: &str, color: Color, depth: usize) -> bool {
            let context = (name.to_ascii_lowercase(), layer.to_ascii_lowercase(), format!("{color:?}"));
            let descend = depth < 64
                && !self.stack.iter().any(|open| open.eq_ignore_ascii_case(name))
                && self.visited.get(&context).is_none_or(|previous| depth < *previous);
            if descend {
                self.visited.insert(context, depth);
                self.stack.push(name.to_owned());
            }
            descend
        }
        fn leave(&mut self) {
            self.stack.pop();
        }
    }
    fn visit<'d>(d: &'d Drawing, e: &Entity, inherited_layer: Option<&str>, inherited_block: Color, state: &mut VisitState<'d>, depth: usize) {
        if depth > 64 {
            return;
        }
        let layer_name = if e.common.layer == "0" { inherited_layer.unwrap_or(&e.common.layer) } else { &e.common.layer };
        let color = resolved(d, e, inherited_layer, inherited_block);
        match &e.kind {
            EntityKind::Insert(insert) => {
                // An INSERT is a container; only its instantiated geometry and attributes count.
                let attmode = d.header.i64("ATTMODE", 1);
                let visible = |hidden: bool| attmode != 0 && (!hidden || attmode == 2);
                let mut atts = None;
                if let Some(block) = d.block(&insert.block) {
                    let block_atts = state.block_atts(&insert.block, block);
                    let descend = state.enter(&insert.block, layer_name, color, depth);
                    let mut carried = None;
                    for (child, tag, invisible) in &block_atts.constants {
                        if visible(*invisible) && !carried.get_or_insert_with(|| insert.attribs_by_tag()).contains_key(&cadcraft_doc::TagKey(tag)) {
                            state.record(resolved(d, child, Some(layer_name), color));
                        }
                    }
                    if descend {
                        for child in block.entities.iter().filter(|child| !matches!(child.kind, EntityKind::AttDef(_))) {
                            visit(d, child, Some(layer_name), color, state, depth + 1);
                        }
                        state.leave();
                    }
                    atts = Some(block_atts);
                }
                for attr in &insert.attribs {
                    if !visible(attr.invisible) || attr.modes.hidden {
                        continue;
                    }
                    let def = atts.as_ref().and_then(|a| a.defs.get(&attr.tag.to_ascii_lowercase()));
                    let attr_layer = match attr.props.layer.as_deref() {
                        Some("0") => inherited_layer.unwrap_or("0"),
                        Some(layer) => layer,
                        None => def.map(|c| c.layer.as_str()).filter(|l| *l != "0").unwrap_or(layer_name),
                    };
                    let attr_color = attr.props.color.or_else(|| def.map(|c| c.color)).unwrap_or(Color::ByBlock);
                    let effective = match attr_color {
                        Color::ByLayer => d.layer(attr_layer).map(|l| l.color).unwrap_or(Color::Index(7)),
                        Color::ByBlock => color,
                        c => c,
                    };
                    state.record(effective);
                }
            }
            EntityKind::AttDef(_) => {} // Definitions do not draw as independent objects.
            kind => {
                state.record(color);
                // What is drawn for the object inside it, as the plot draws it: a proxy's graphics,
                // and the block a dimension was drawn into, take their layer 0 and ByBlock from it.
                match kind {
                    EntityKind::Unknown(u) => {
                        for graphic in &u.graphics {
                            visit(d, graphic, Some(layer_name), color, state, depth + 1);
                        }
                    }
                    EntityKind::Dimension(dm) => {
                        if let Some((name, block)) = dm.block.as_deref().and_then(|name| d.block(name).map(|block| (name, block)))
                            && state.enter(name, layer_name, color, depth)
                        {
                            for child in block.entities.iter() {
                                visit(d, child, Some(layer_name), color, state, depth + 1);
                            }
                            state.leave();
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let mut state = VisitState { rgb: BTreeSet::new(), used: BTreeSet::new(), stack: Vec::new(), visited: HashMap::new(), atts: HashMap::new() };
    for e in d.model.iter() {
        visit(d, e, None, Color::Index(7), &mut state, 0);
    }
    for layout in &d.layouts {
        for e in layout.entities.iter() {
            visit(d, e, None, Color::Index(7), &mut state, 0);
        }
    }
    (state.used, state.rgb)
}

/// The colour a style stores for a colour picked from the palette. Index colour 7 shows white on
/// the dark screen but prints black on paper, which is what a style's colour is for: storing its
/// screen white would print those objects white on white paper.
fn picked_rgb(picked: Color) -> cadcraft_color::Rgb {
    if picked == Color::Index(7) { cadcraft_color::Rgb(0, 0, 0) } else { picked.resolve(Color::WHITE, Color::WHITE) }
}

fn style_aci(name: &str) -> Option<u8> {
    name.strip_prefix("Color_").and_then(|s| s.parse::<u8>().ok()).filter(|i| *i > 0)
}

// Clip content to the cell: even a 25-pixel column must not displace its neighbour.
fn cell(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    // Reserve the exact footprint in the parent before laying out any controls.
    // A child widget may request more space, but cannot move subsequent columns.
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child.add_space(CELL_PADDING.min((width - 1.0).max(0.0)));
    add(&mut child);
    rect
}

// Draw the handle on the actual right border, not after the heading text.
fn resize_handle(ui: &mut egui::Ui, rect: egui::Rect, index: usize, width: f32, columns: &mut ColumnWidths, fit: f32) {
    let x = rect.right();
    let hit = egui::Rect::from_min_max(egui::pos2(x - 4.0, rect.top()), egui::pos2(x + 4.0, rect.bottom()));
    let response = ui
        .interact(hit, ui.scope_id().with(("pstyle_resize", index)), egui::Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        .on_hover_text(crate::tl!("Drag to resize; double-click to fit"));
    ui.painter().vline(x, rect.y_range(), egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color));
    if response.dragged() {
        columns.widths[index] = (width + response.drag_delta().x).max(MIN_WIDTH);
        columns.manual[index] = true;
    }
    if response.double_clicked() {
        columns.widths[index] = fit.max(MIN_WIDTH);
        columns.manual[index] = false;
    }
}

type Sort = Option<(usize, bool)>;
#[derive(Clone, Default)]
struct TableUiState {
    table: String,
    used_key: Option<(u64, u64)>,
    used: BTreeSet<u8>,
    rgb: BTreeSet<String>,
    used_only: bool,
    fit: Option<std::sync::Arc<Fitted>>,

    selected: BTreeSet<String>,
    sort: Option<(usize, bool)>,
    secondary: Option<(usize, bool)>,
    // Sorting is a snapshot: editing a value must not move its widget mid-interaction.
    displayed_order: Vec<String>,
    applied_sort: Option<(Sort, Sort)>,
    sort_dirty: bool,
}

struct Fitted {
    table: cadcraft_doc::PlotStyleTable,
    types: Vec<String>,
    font: egui::FontId,
    headings: [&'static str; 7],
    widths: [f32; 7],
}
fn aci_swatch(index: usize) -> egui::Color32 {
    let c = aci_rgb(index.min(255) as u8);
    egui::Color32::from_rgb(c.0, c.1, c.2)
}

fn swatch(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 1.0, color);
    ui.painter().rect_stroke(rect, 1.0, egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.fg_stroke.color), egui::StrokeKind::Inside);
}

pub(super) fn show(
    ui: &mut egui::Ui,
    table: &cadcraft_doc::PlotStyleTable,
    linetypes: &[String],
    d: &Drawing,
    key: (u64, u64),
    in_folder: bool,
    fixed_height: Option<f32>,
) -> Vec<Value> {
    let ctx = ui.ctx().clone();
    let named = !table.is_color_dependent();
    let sel = format!("{}:{in_folder}:{}", key.0, table.name);
    let mut state =
        temp::<TableUiState>(&ctx, "pstyle_ui_state").filter(|s| s.table == sel).unwrap_or_else(|| TableUiState { table: sel, ..Default::default() });
    let mut action = Vec::new();
    if !named && state.used_key != Some(key) {
        (state.used, state.rgb) = drawing_colors(d);
        state.used_key = Some(key);
    }
    if !named {
        Checkbox::new(Bind::bound(&mut state.used_only)).label(crate::tl!("Show only used colors")).show(ui);
    }
    let is_used = |name: &str| style_aci(name).is_some_and(|i| state.used.contains(&i)) || state.rgb.contains(name);
    // Selection is keyed by style name, never by its displayed row position.
    let split = if named { table.styles.len() } else { cadcraft_doc::CTB_STYLES.min(table.styles.len()) };
    let (standard, overrides) = table.styles.split_at(split);
    let saved: BTreeSet<_> = overrides.iter().map(|s| s.name.as_str()).collect();
    let additional: Vec<_> = state
        .rgb
        .iter()
        .filter(|n| !saved.contains(n.as_str()))
        .filter_map(|n| cadcraft_color::Rgb::parse_hex(n))
        .map(|c| table.new_rgb_style(c))
        .collect();
    let mut rows: Vec<_> = overrides.iter().chain(&additional).chain(standard).collect();
    macro_rules! sort_key {
        ($style:expr, $col:expr) => {
            match $col {
                0 => $style.name.to_lowercase(),
                1 => $style.color.map(|c| c.hex()).unwrap_or_default(),
                2 => format!("{}", u8::from($style.grayscale)),
                3 => format!("{:03}", $style.screening),
                4 => $style.linetype.clone().unwrap_or_default().to_lowercase(),
                5 => format!("{:05}", $style.lineweight.unwrap_or(0)),
                6 => format!("{}", u8::from(is_used(&$style.name))),
                _ => $style.name.to_lowercase(),
            }
        };
    }
    // Re-sort only when the sorting choice or the set of styles changes.
    // Applying an edit can change a sorting key, but must not reposition the
    // active DragValue/TextEdit widget before the user finishes interacting.
    let sort_config = (state.sort, state.secondary);
    let row_names: BTreeSet<_> = rows.iter().map(|st| st.name.as_str()).collect();
    let saved_names: BTreeSet<_> = state.displayed_order.iter().map(String::as_str).collect();
    let interacting = ui.input(|i| i.pointer.any_down()) || ui.memory(|m| m.focused().is_some());
    let edited = state.fit.as_ref().is_some_and(|fit| fit.table.styles != table.styles);
    state.sort_dirty |= edited;
    if state.applied_sort != Some(sort_config) || row_names != saved_names || (state.sort_dirty && !interacting) {
        state.sort_dirty = false;
        if let Some((col, descending)) = state.sort {
            rows.sort_by(|a, b| {
                let mut cmp = sort_key!(a, col).cmp(&sort_key!(b, col));
                if descending {
                    cmp = cmp.reverse();
                }
                if cmp == std::cmp::Ordering::Equal
                    && let Some((second, reverse)) = state.secondary
                {
                    cmp = sort_key!(a, second).cmp(&sort_key!(b, second));
                    if reverse {
                        cmp = cmp.reverse();
                    }
                }
                cmp
            });
        }
        state.displayed_order = rows.iter().map(|st| st.name.clone()).collect();
        state.applied_sort = Some(sort_config);
    } else {
        let positions: BTreeMap<&str, usize> = state.displayed_order.iter().enumerate().map(|(index, name)| (name.as_str(), index)).collect();
        rows.sort_by_key(|st| positions.get(st.name.as_str()).copied().unwrap_or(usize::MAX));
    }
    // Remove names deleted from the table so a later batch edit cannot recreate them.
    let current_names: BTreeSet<String> = rows.iter().map(|st| st.name.clone()).collect();
    state.selected.retain(|name| current_names.contains(name));
    if state.used_only && !named {
        rows.retain(|st| is_used(&st.name));
        state.selected.retain(|name| is_used(name));
    }
    let count = 7;
    let (state_id, mut columns) = column_state(&ctx, named);
    let fit_requested = Button::new(crate::tl!("Fit columns")).show(ui).clicked();
    let height = fixed_height
        .unwrap_or_else(|| (ui.available_height().min(ui.clip_rect().bottom() - ui.cursor().top()) - if named { 125.0 } else { 85.0 }).max(120.0));
    let headings = [
        crate::tl!("Plot style"),
        crate::tl!("Color"),
        crate::tl!("Grayscale"),
        crate::tl!("Screening"),
        crate::tl!("Linetype"),
        crate::tl!("Lineweight"),
        if named { crate::tl!("Remove") } else { crate::tl!("Used") },
    ];
    let font = crate::theme::body();
    let fitted = if let Some(f) =
        state.fit.as_ref().filter(|f| !fit_requested && f.table == *table && f.types == linetypes && f.font == font && f.headings == headings)
    {
        f.widths
    } else {
        let mut fitted = [MIN_WIDTH; 7];
        for i in 0..count {
            fitted[i] = text_width(ui, headings[i]) + 26.0;
        }
        for st in &rows {
            fitted[0] = fitted[0].max(text_width(ui, &st.name) + 40.0);
            fitted[1] = fitted[1].max(text_width(ui, &st.color.map(|c| c.hex()).unwrap_or_else(|| crate::tl!("Object").to_owned())) + 42.0);
            fitted[3] = fitted[3].max(text_width(ui, &format!("{} %", st.screening)) + 28.0);
            fitted[4] = fitted[4].max(text_width(ui, st.linetype.as_deref().unwrap_or(crate::tl!("Default"))) + 42.0);
            let lw = st.lineweight.map(|w| format!("{:.2} mm", f64::from(w) / 100.0)).unwrap_or_else(|| crate::tl!("Default").to_owned());
            fitted[5] = fitted[5].max(text_width(ui, &lw) + 42.0);
        }
        for name in linetypes {
            fitted[4] = fitted[4].max(text_width(ui, name) + 42.0);
        }
        for mm in LINEWEIGHTS {
            fitted[5] = fitted[5].max(text_width(ui, &format!("{mm:.2} mm")) + 42.0);
        }
        state.fit = Some(std::sync::Arc::new(Fitted { table: table.clone(), types: linetypes.to_vec(), font, headings, widths: fitted }));
        fitted
    };
    if fit_requested {
        columns.manual = [false; 7];
    }
    let widths = displayed_widths(&columns, count, &fitted);
    let total_width = widths[..count].iter().sum::<f32>() + COLUMN_GAP * count as f32;
    Text::new(format!("{} {}", state.selected.len(), crate::tl!("styles selected"))).show(ui);
    // One scrollable grid: a single horizontal coordinate system for headers and rows.
    // The selection checkboxes share the same vertical scroll as their data rows.
    let mut grid = egui::ScrollArea::horizontal().id_salt("pstyle_horizontal").auto_shrink([false, false]);
    if fixed_height.is_some() {
        grid = grid.max_height(height);
    }
    grid.show(ui, |ui| {
        ui.set_min_width(total_width + 36.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COLUMN_GAP;
            let all = !rows.is_empty() && rows.iter().all(|s| state.selected.contains(&s.name));
            let mut check = all;
            if Checkbox::new(Bind::bound(&mut check)).show(ui).response.accessible_name(crate::tl!("Select all displayed styles")).changed() {
                for st in &rows {
                    if check {
                        state.selected.insert(st.name.clone());
                    } else {
                        state.selected.remove(&st.name);
                    }
                }
            }
            for i in 0..count {
                let label = if let Some((_, desc)) = state.secondary.filter(|(c, _)| *c == i) {
                    format!("{} {}2", headings[i], if desc { "▼" } else { "▲" })
                } else if let Some((col, desc)) = state.sort {
                    if col == i { format!("{} {}", headings[i], if desc { "▼" } else { "▲" }) } else { headings[i].to_owned() }
                } else {
                    headings[i].to_owned()
                };
                let rect = cell(ui, widths[i], |ui| {
                    let help = match i {
                        4 => Some(crate::tl!("Use object linetype")),
                        5 => Some(crate::tl!("Use object lineweight")),
                        _ => None,
                    };
                    let mut help_text = help.map(|_| Text::new("?"));
                    let help_size = help_text.as_mut().map(|text| text.measure_in(ui, Proposal::Ideal));
                    let reserve = help_size.map_or(0.0, |size| size.x + ui.spacing().item_spacing.x + 2.0);
                    let mut button = Button::new(label);
                    let ideal = button.measure_in(ui, Proposal::Ideal);
                    let width = ideal.x.min((ui.available_width() - reserve).max(0.0));
                    let (_, btn_rect) = ui.allocate_space(egui::vec2(width, ideal.y));
                    if button.show_at(ui, btn_rect).clicked() {
                        let secondary = ui.input(|input| input.modifiers.shift) && state.sort.is_some_and(|(c, _)| c != i);
                        let next = match if secondary { state.secondary } else { state.sort } {
                            Some((c, false)) if c == i => Some((i, true)),
                            Some((c, true)) if c == i => None,
                            _ => Some((i, false)),
                        };
                        if secondary {
                            state.secondary = next;
                        } else {
                            state.sort = next;
                            state.secondary = None;
                        }
                    }
                    if let (Some(text), Some(size), Some(tip)) = (help_text, help_size, help) {
                        let (_, help_rect) = ui.allocate_space(size);
                        text.show_at(ui, help_rect).on_hover_text(tip);
                    }
                });
                resize_handle(ui, rect, i, widths[i], &mut columns, fitted[i]);
            }
        });
        let linetype_entries: Vec<Entry<Option<String>>> = std::iter::once(Entry::new(None, crate::tl!("Default")))
            .chain(linetypes.iter().map(|n| Entry::new(Some(n.clone()), n.clone())))
            .collect();
        let lineweight_entries: Vec<Entry<Option<u16>>> = std::iter::once(Entry::new(None, crate::tl!("Default")))
            .chain(LINEWEIGHTS.iter().map(|mm| Entry::new(Some((mm * 100.0).round() as u16), format!("{mm:.2} mm"))))
            .collect();
        egui::ScrollArea::vertical().id_salt("pstyle_rows_vertical").max_height(height - 30.0).auto_shrink([false, false]).show(ui, |ui| {
            for st in &rows {
                // A field keeps a draft between passes. Scope it to the drawing and source of
                // this table, while keeping it stable through edits and sorting.
                ui.push_id((&state.table, &st.name), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = COLUMN_GAP;
                        let mut checked = state.selected.contains(&st.name);
                        if Checkbox::new(Bind::bound(&mut checked))
                            .show(ui)
                            .response
                            .accessible_name(format!("{} {}", crate::tl!("Select"), st.name))
                            .changed()
                        {
                            if checked {
                                state.selected.insert(st.name.clone());
                            } else {
                                state.selected.remove(&st.name);
                            }
                        }
                        let label = |i: usize| format!("{} {}", headings[i], st.name);
                        let mut edit = |key: &str, value: Value| {
                            let mut add = |name: &str| action.push(json!({"action":"set","name":table.name,"style":{"name":name,(key):value}}));
                            if state.selected.contains(&st.name) {
                                for name in &state.selected {
                                    add(name);
                                }
                            } else {
                                add(&st.name);
                            }
                        };
                        cell(ui, widths[0], |ui| {
                            let index = style_aci(&st.name).map(usize::from).unwrap_or(7);
                            if !named {
                                let color = cadcraft_doc::PlotStyleTable::rgb_key(&st.name)
                                    .map_or_else(|| aci_swatch(index), |c| egui::Color32::from_rgb(c.0, c.1, c.2));
                                swatch(ui, color);
                            } else if let Some(c) = st.color {
                                swatch(ui, egui::Color32::from_rgb(c.0, c.1, c.2));
                            }
                            Text::new(st.name.clone()).elide(craft::ui::display::Elide::End).show(ui);
                        });
                        cell(ui, widths[1], |ui| {
                            let current = st.color.map(Color::True).unwrap_or(Color::Index(7));
                            let id = ui.scope_id().with(("pstyle_color", &st.name));
                            let text = st.color.map(|c| c.hex()).unwrap_or_else(|| crate::tl!("Object").to_owned());
                            if let Some(rgb) = st.color {
                                swatch(ui, egui::Color32::from_rgb(rgb.0, rgb.1, rgb.2));
                            }
                            let mut button = Button::new(format!("{text} {}", label(1))).painted(text);
                            let ideal = button.measure_in(ui, Proposal::Ideal);
                            let width = ideal.x.min(ui.available_width().max(0.0));
                            let (_, btn_rect) = ui.allocate_space(egui::vec2(width, ideal.y));
                            let response = button.show_at(ui, btn_rect).response;
                            Popover::new(crate::tl!("Color"), Bind::kept())
                                .id(id.with("popover"))
                                .overlay(|o| o.opened_by(&response, Trigger::Click).min_width(MinWidth::Points(310.0)))
                                .show(ui, |ui, cx| {
                                    if Button::new(crate::tl!("Object color")).show(ui).clicked() {
                                        edit("color", Value::Null);
                                        cx.request_close();
                                    }
                                    if let Some(picked) = crate::layers::color_palette(ui, id, current, false) {
                                        let rgb = picked_rgb(picked);
                                        edit("color", json!(rgb.hex()));
                                        cx.request_close();
                                    }
                                });
                        });
                        cell(ui, widths[2], |ui| {
                            let mut gray = st.grayscale;
                            if Checkbox::new(Bind::bound(&mut gray))
                                .show(ui)
                                .response
                                .accessible_name(label(2))
                                .on_hover_text(crate::tl!("Print in grayscale"))
                                .changed()
                            {
                                edit("grayscale", json!(gray));
                            }
                        });
                        cell(ui, widths[3], |ui| {
                            let field = NumberField::named(label(3), Bind::given(f64::from(st.screening.min(100))))
                                .range(0.0..=100.0)
                                .whole_only(true)
                                .max_decimals(0)
                                .unit("%")
                                .sizing(Sizing::Content)
                                .show(ui);
                            if let Some(value) = field.edit.events.committed() {
                                edit("screening", json!(*value as u8));
                            }
                        });
                        cell(ui, widths[4], |ui| {
                            let current =
                                st.linetype.as_ref().map(|value| linetypes.iter().find(|n| n.eq_ignore_ascii_case(value)).unwrap_or(value).clone());
                            let pick = crate::framework::select(label(4), Bind::given(current), &linetype_entries)
                                .id_salt(("pstyle_lt", &st.name))
                                .unlisted_label(st.linetype.clone().unwrap_or_else(|| crate::tl!("Default").to_owned()))
                                .sizing(Sizing::FillWidth)
                                .show(ui);
                            if let Some(value) = pick.events.committed() {
                                edit("linetype", json!(value));
                            }
                        });
                        cell(ui, widths[5], |ui| {
                            let shown =
                                st.lineweight.map(|w| format!("{:.2} mm", f64::from(w) / 100.0)).unwrap_or_else(|| crate::tl!("Default").to_string());
                            let pick = crate::framework::select(label(5), Bind::given(st.lineweight), &lineweight_entries)
                                .id_salt(("pstyle_lw", &st.name))
                                .unlisted_label(shown)
                                .sizing(Sizing::FillWidth)
                                .show(ui);
                            if let Some(value) = pick.events.committed() {
                                edit("lineweight", json!(value.map(|w| f64::from(w) / 100.0)));
                            }
                        });

                        if !named && !saved.contains(st.name.as_str()) {
                            cell(ui, widths[6], |ui| {
                                if is_used(&st.name) {
                                    Text::new(crate::tl!("Yes")).show(ui).on_hover_text(crate::tl!("Color used by at least one object"));
                                }
                            });
                        }
                        if named || saved.contains(st.name.as_str()) {
                            cell(ui, widths[6], |ui| {
                                let normal = st.name.eq_ignore_ascii_case(cadcraft_doc::NORMAL_STYLE);
                                if Button::new(crate::tl!("Remove")).enabled(!normal).show(ui).clicked() {
                                    state.selected.remove(&st.name);
                                    action.push(json!({ "action": "set", "name": table.name, "removeStyle": st.name }));
                                }
                            });
                        }
                    });
                });
            }
        });
    });
    ctx.data_mut(|d| d.insert_persisted(state_id, columns));

    set_temp(&ctx, "pstyle_ui_state", state);
    action
}

#[test]
fn bylayer_attribute_explicitly_on_layer_zero_uses_that_layer() {
    use cadcraft_doc::{Attrib, Common, Insert, Space};
    let mut drawing = Drawing::default();
    drawing.layer_mut("0").unwrap().color = Color::Index(3);
    drawing.ensure_layer("Frame");
    drawing.layer_mut("Frame").unwrap().color = Color::Index(4);
    let mut attr: Attrib = serde_json::from_value(json!({"tag":"ID","text":{"value":"A","height":1,"insert":[0,0,0]}})).unwrap();
    attr.props.layer = Some("0".into());
    attr.props.color = Some(Color::ByLayer);
    let insert = Insert { block: "Frame".into(), attribs: vec![attr], ..Default::default() };
    drawing.add(&Space::Model, Common { layer: "Frame".into(), ..Default::default() }, EntityKind::Insert(insert)).unwrap();
    assert_eq!(drawing_colors(&drawing).0, BTreeSet::from([3]));
}

#[test]
fn colors_of_proxy_graphics_and_dimension_blocks_are_collected() {
    use cadcraft_doc::{Block, Common, Dimension, Entity, Handle, Line, Space, Unknown};
    use std::sync::Arc;
    let true_line = |handle: u64, rgb: cadcraft_color::Rgb| {
        let mut e = Entity::new(Handle(handle), EntityKind::Line(Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(1.0, 0.0, 0.0) }));
        e.common.color = Color::True(rgb);
        e
    };
    let mut drawing = Drawing::default();
    // A proxy drawn in colour 7 whose graphics hold a true colour.
    let proxy =
        Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![true_line(0x900, cadcraft_color::Rgb(0x34, 0x78, 0xB6))] };
    drawing.add(&Space::Model, Common::default(), EntityKind::Unknown(proxy)).unwrap();
    // A dimension in colour 7 whose block holds another one, and a block that refers to itself.
    let mut block = Block::new("*D1");
    block.entities.push(true_line(0x901, cadcraft_color::Rgb(0xBF, 0x14, 0x60)));
    drawing.blocks.insert("*D1".into(), Arc::new(block));
    let dimension: Dimension = serde_json::from_value(json!({
        "kind": "aligned", "defpt": [0, 0, 0], "textMid": [0, 0, 0], "block": "*D1"
    }))
    .unwrap();
    let looped = Dimension { block: Some("*D2".into()), ..dimension.clone() };
    let mut own = Block::new("*D2");
    own.entities.push(Entity::new(Handle(0x902), EntityKind::Dimension(looped.clone())));
    own.entities.push(Entity::new(Handle(0x903), EntityKind::Dimension(looped.clone())));
    drawing.blocks.insert("*D2".into(), Arc::new(own));
    drawing.add(&Space::Model, Common::default(), EntityKind::Dimension(dimension)).unwrap();
    drawing.add(&Space::Model, Common::default(), EntityKind::Dimension(looped)).unwrap();
    let (used, rgb) = drawing_colors(&drawing);
    assert!(used.contains(&7));
    assert_eq!(rgb, BTreeSet::from(["#3478B6".to_string(), "#BF1460".to_string()]));
}

#[test]
fn picking_index_color_7_for_a_style_stores_black() {
    assert_eq!(picked_rgb(Color::Index(7)), cadcraft_color::Rgb(0, 0, 0));
    assert_eq!(picked_rgb(Color::Index(1)), aci_rgb(1));
    assert_eq!(picked_rgb(Color::True(cadcraft_color::Rgb(1, 2, 3))), cadcraft_color::Rgb(1, 2, 3));
}

#[test]
fn screening_drafts_stay_with_the_drawing() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let table = cadcraft_doc::PlotStyleTable::named("Plan.stb", "", vec![cadcraft_doc::PlotStyle::object("Walls")]);
    let drawing = Drawing::default();
    let mut h =
        egui_kittest::Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(1200.0, 500.0)).build_ui_state(
            |ui, uid: &mut u64| {
                let edits = show(ui, &table, &[], &drawing, (*uid, 0), false, None);
                assert!(edits.is_empty(), "a draft should not edit the other drawing");
            },
            1,
        );
    h.run_steps(3);
    let value = |h: &egui_kittest::Harness<'_, u64>| h.get_by_label("Screening Walls").accesskit_node().value().unwrap().to_string();
    let stored = value(&h);
    h.get_by_label("Screening Walls").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.get_by_label("Screening Walls").type_text("80");
    h.run_steps(2);
    assert_ne!(value(&h), stored);
    *h.state_mut() = 2;
    h.run_steps(3);
    assert_eq!(value(&h), stored);
}
