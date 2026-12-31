//! The in-place MTEXT editor: while MTEXT asks for its text, a text box opens on the canvas at
//! the text's location and width with a formatting toolbar (font, height, bold, italic,
//! underline, overline, colour, alignment, lists, tabs) and a ruler for the paragraph's indents
//! and tab stops. The text and its formats live in the engine's
//! [`cadcraft_engine::mtext_edit::Formatted`]; this file only draws and forwards edits. TEXTEDIT
//! (and so a double-click) on an existing MTEXT opens it here with its contents (#842).

use craft::ui::display::{Divider, Shade, Text};
use std::sync::Arc;

use cadcraft_engine::mtext_edit::{CharFmt, Flag, Formatted, ListStyle, MTextColor, ParaAlign, TabKind};
use craft::behavior::IconId;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, MemoKey, MemoProps, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::primitives::{Glyph, IconSpec};
use craft::ui::style::{TypeRole, UiTokens};
use craft::ui::text::{NumberField, NumberFit};
use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Align2, Color32, FontId, Rect, Sense, Shape, Stroke, TextFormat, pos2, vec2};

use crate::CadApp;
use crate::theme::Tokens;

/// Smallest and largest size of the text in the box, in points: the box stays readable at any zoom.
const MIN_PX: f32 = 13.0;
const MAX_PX: f32 = 36.0;
/// Families the font list offers where no installed font is known (the web build).
const FAMILIES: [&str; 6] = ["Arial", "Times New Roman", "Courier New", "Verdana", "Georgia", "Calibri"];
/// The standard colours (ACI 1..=7) of the colour menu.
const SWATCHES: [u16; 7] = [1, 2, 3, 4, 5, 6, 7];
/// Ruler snap, in text heights.
const SNAP: f64 = 0.25;

/// Keep the actual diameter character in editable text even without optional fonts.
/// This original circle-and-slash rasterizer is a last fallback, after installed fonts.
pub(crate) fn install_diameter_glyph(ctx: &egui::Context) {
    ctx.add_glyph_rasterizer(egui::GlyphRasterizer::new("cadcraft::diameter", |request| {
        if request.cluster != "⌀" || !request.font_size_px.is_finite() || !(1.0..=1024.0).contains(&request.font_size_px) {
            return None;
        }
        let size = request.font_size_px;
        let side = (size * 0.8).ceil() as usize + 2;
        let center = vec2(1.0 + size * 0.4, 1.0 + size * 0.4);
        let radius = size * 0.3;
        let half_stroke = (size * 0.05).max(1.0) * 0.5;
        let start = center + vec2(-radius, radius);
        let segment = vec2(2.0 * radius, -2.0 * radius);
        let mut pixels = Vec::with_capacity(side * side);
        for y in 0..side {
            for x in 0..side {
                let point = vec2(x as f32 + 0.5, y as f32 + 0.5);
                let ring_distance = ((point - center).length() - radius).abs();
                let along = ((point - start).dot(segment) / segment.length_sq()).clamp(0.0, 1.0);
                let slash_distance = (point - (start + segment * along)).length();
                let alpha = ((half_stroke + 0.5 - ring_distance.min(slash_distance)).clamp(0.0, 1.0) * 255.0).round() as u8;
                pixels.push(Color32::from_white_alpha(alpha));
            }
        }
        Some(egui::RasterizedGlyph {
            bitmap: egui::GlyphBitmap {
                image: egui::ColorImage::new([side, side], pixels),
                offset_px: vec2(0.0, -size * 0.8 - 1.0),
                is_color: false,
            },
            advance_px: size * 0.85 + 2.0,
        })
    }));
}

#[derive(Clone)]
struct State {
    fmt: Formatted,
    /// Format of the next typed character when nothing is selected.
    typing: CharFmt,
    /// Caret the `typing` format was set for.
    typing_at: usize,
    /// Height of the toolbar and ruler above the text box (last frame).
    top: f32,
    /// Selection (characters) of the last frame, for toolbar actions of this one.
    sel: (usize, usize),
    /// A caret position to set on the text box in the next frame (after a toolbar insertion).
    caret: Option<usize>,
    /// The text box has had the keyboard focus. It takes it when the editor opens and again after
    /// a toolbar button, which clears this.
    focused: bool,
    /// The MTEXT the state was made for (its insertion point and contents when it opened): a
    /// state kept for another one is not reused, so one MTEXT's text never goes to the next.
    target: Option<(cadcraft_engine::geom::Vec3, String)>,
}

fn state_id() -> egui::Id {
    egui::Id::unique("mtext_editor_state")
}

fn edit_id() -> egui::Id {
    egui::Id::unique("mtext_editor_text")
}

/// The ACI index or true colour as a screen colour.
fn color32(c: MTextColor) -> Color32 {
    let rgb = match c {
        MTextColor::Aci(v) => cadcraft_color::aci_rgb(u8::try_from(v).unwrap_or(7)),
        MTextColor::Rgb(v) => cadcraft_color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
    };
    Color32::from_rgb(rgb.0, rgb.1, rgb.2)
}

/// A run's screen colour: `default` (the theme's text) when it has no inline colour or is ByLayer.
fn run_color32(c: Option<MTextColor>, default: Color32) -> Color32 {
    match c {
        None | Some(MTextColor::Aci(256)) => default,
        Some(c) => color32(c),
    }
}

/// The RGB picker's start value: the colour the run's swatch shows.
fn picker_rgb(c: Option<MTextColor>, default: Color32) -> [u8; 3] {
    let k = run_color32(c, default);
    [k.r(), k.g(), k.b()]
}

/// The MTEXT the editor is open on: MTEXT, or TEXTEDIT on an MTEXT, is collecting its text.
pub(crate) fn editing(app: &CadApp) -> Option<cadcraft_engine::doc::MText> {
    let mtext = app.session.editing_mtext()?;
    app.session.current_prompt().is_some_and(|p| p.accept.text && !p.accept.point).then_some(mtext)
}

/// Show the editor while it is open ([`editing`]); clears its state when it is not.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    let Some(mt) = editing(app) else {
        ctx.data_mut(|d| d.remove::<State>(state_id()));
        return;
    };
    let t = Tokens::get();
    let (rect, scale) = app.canvas.xf.map_or((ctx.content_rect(), 20.0), |x| (x.rect, x.scale.max(1e-6)));
    let target = (mt.insert, mt.contents.clone());
    let kept = ctx.data_mut(|d| d.get_temp::<State>(state_id())).filter(|st| st.target.as_ref() == Some(&target));
    let mut st = kept.unwrap_or_else(|| {
        // An existing MTEXT (TEXTEDIT) starts with its contents and their formats.
        let mut fmt = if mt.contents.is_empty() { Formatted::default() } else { Formatted::from_contents_with_height(&mt.contents, Some(mt.height)) };
        if let Some(f) = app.session.doc().ok().and_then(|d| d.text_style(&mt.style).map(|s| s.font.clone())) {
            // A family name, not a font file (`txt.shx`, `arial.ttf`).
            if !f.is_empty() && !f.contains('.') {
                fmt.base_font = f;
            }
        }
        // An existing text opens with the caret at its end.
        let caret = (!fmt.is_empty()).then(|| fmt.len());
        State { fmt, typing: CharFmt::default(), typing_at: 0, top: 70.0, sel: (0, 0), caret, focused: false, target: Some(target.clone()) }
    });
    let base_h = if mt.height > 0.0 { mt.height } else { 0.2 };
    let px = ((base_h * scale) as f32).clamp(MIN_PX, MAX_PX);
    let width = if mt.width > 0.0 { ((mt.width * scale) as f32).clamp(280.0, rect.width().max(280.0) * 0.9) } else { 380.0 };
    // The box's top-left corner on screen (rotation is ignored while editing).
    let code = usize::from(mt.attach.clamp(1, 9) - 1);
    let (col, row) = ((code % 3) as f64, (code / 3) as f64);
    let ww = f64::from(width) / scale;
    let corner = cadcraft_geom::Vec2::new(mt.insert.x - col * ww / 2.0, mt.insert.y + row * base_h * 2.0);
    let at = app.canvas.xf.map_or(rect.center(), |x| x.to_screen(corner));
    let max_x = (rect.right() - width - 8.0).max(rect.left());
    let pos = pos2(at.x.clamp(rect.left(), max_x), at.y.clamp(rect.top() + st.top, (rect.bottom() - 120.0).max(rect.top() + st.top)));

    // Read before the editor draws: a list closes itself on an Escape while it is drawn.
    let craft_popup = !craft::ui::runtime::overlay::open_popups(ctx).is_empty();
    let popup_open = egui::Popup::is_any_open(ctx) || craft_popup;
    if craft_popup && !craft::ui::runtime::keys::escape_places(ctx).is_empty() && !crate::keys::recording(ctx) {
        craft::ui::runtime::overlay::close_popups(ctx);
        st.focused = false;
    }
    let mut done = Done::No;
    let top_start = pos.y - st.top;
    egui::Area::new(egui::Id::unique("mtext_editor_area")).order(egui::Order::Foreground).fixed_pos(pos2(pos.x, top_start)).show(ctx, |ui| {
        egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.accent)).inner_margin(egui::Margin::same(0)).show(ui, |ui| {
            ui.set_width(width);
            let y0 = ui.cursor().top();
            toolbar(ui, &mut st, base_h);
            ruler(ui, &mut st, px, width, base_h);
            st.top = ui.cursor().top() - y0;
            text_box(ui, &mut st, base_h, px, width, &t);
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                if Button::new(crate::tl!("OK")).show(ui).clicked() {
                    done = Done::Ok;
                }
                if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                    done = Done::Cancel;
                }
                let finish = if ui.ctx().os().is_mac() { crate::tl!("⌘↩ to finish") } else { crate::tl!("Ctrl+Enter to finish") };
                Text::new(finish.to_string()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            });
        });
    });
    // Esc or Ctrl+Enter while a shortcut is being recorded is the recorder's; an Esc in an open
    // list closes the list and keeps the text.
    let recording = crate::keys::recording(ctx);
    if !recording && !popup_open && crate::framework::escape_pressed(ctx) {
        done = Done::Cancel;
    } else if !recording && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
        done = Done::Ok;
    }
    match done {
        Done::No => {
            ctx.data_mut(|d| d.insert_temp(state_id(), st));
        }
        Done::Ok => {
            ctx.data_mut(|d| d.remove::<State>(state_id()));
            // The editor holds the whole contents: one input, then Enter ends MTEXT's text entry.
            // Emptied while editing an existing MTEXT: it keeps its text (Enter), as TEXTEDIT
            // keeps it for an empty answer, and for one left unchanged (no undo step).
            let textedit = app.session.running.as_ref().is_some_and(|r| r.id == "textedit");
            let contents = st.fmt.to_contents();
            let unchanged = textedit && Formatted::leaves_unchanged(&mt.contents, Some(mt.height), &contents);
            if !st.fmt.is_empty() && !unchanged {
                let _ = app.session.input(cadcraft_engine::Input::Text(contents));
            } else if textedit {
                let _ = app.session.input(cadcraft_engine::Input::Enter);
            }
            if app.session.running.as_ref().is_some_and(|r| r.id == "mtext") {
                let _ = app.session.input(cadcraft_engine::Input::Enter);
            }
        }
        Done::Cancel => {
            ctx.data_mut(|d| d.remove::<State>(state_id()));
            app.session.cancel();
        }
    }
}

#[derive(PartialEq)]
enum Done {
    No,
    Ok,
    Cancel,
}

/// Change the selected characters' format, or the next typed ones' when nothing is selected.
fn change(st: &mut State, f: impl Fn(&mut CharFmt)) {
    let (a, b) = st.sel;
    if a == b {
        f(&mut st.typing);
    } else {
        st.fmt.edit(a.min(b)..a.max(b), f);
    }
}

fn current(st: &State) -> CharFmt {
    let (a, b) = st.sel;
    if a == b { st.typing.clone() } else { st.fmt.fmt_at(a.min(b)) }
}

fn toggle(st: &mut State, flag: Flag) {
    let (a, b) = st.sel;
    if a == b {
        let on = !flag_of(&st.typing, flag);
        change(st, |c| set_flag(c, flag, on));
    } else {
        st.fmt.toggle(a.min(b)..a.max(b), flag);
    }
}

fn flag_of(c: &CharFmt, f: Flag) -> bool {
    match f {
        Flag::Bold => c.bold,
        Flag::Italic => c.italic,
        Flag::Underline => c.underline,
        Flag::Overline => c.overline,
    }
}

fn set_flag(c: &mut CharFmt, f: Flag, on: bool) {
    match f {
        Flag::Bold => c.bold = on,
        Flag::Italic => c.italic = on,
        Flag::Underline => c.underline = on,
        Flag::Overline => c.overline = on,
    }
}

/// Cached filtered MTEXT font families, rebuilt only when installed fonts change.
/// Names with a leading dot (hidden macOS system fonts) or MTEXT formatting delimiters are omitted.
fn mtext_font_families(ctx: &egui::Context) -> std::sync::Arc<Vec<String>> {
    let id = egui::Id::unique("mtext_font_entries");
    let generation = cadcraft_fonts::ttf::generation();
    if let Some((g, cached)) = ctx.data(|m| m.get_temp::<(u64, std::sync::Arc<Vec<String>>)>(id))
        && g == generation
    {
        return cached;
    }
    let installed = crate::managers::installed_fonts(ctx);
    let listed = |f: &&str| !f.starts_with('.') && !f.contains([';', '|', '{', '}', '\\']);
    let mut families: Vec<&str> = installed.iter().map(|e| e.family.as_str()).filter(listed).collect();
    families.dedup();
    if families.is_empty() {
        families.extend(FAMILIES);
    }
    let names: Vec<String> = families.iter().map(|f| (*f).to_string()).collect();
    let cached = std::sync::Arc::new(names);
    ctx.data_mut(|m| m.insert_temp(id, (generation, cached.clone())));
    cached
}

#[derive(Clone, Default)]
struct FontPickerState {
    open: bool,
    query: String,
    focused_search: bool,
    navigated: bool,
    just_opened: bool,
    generation: u64,
    last_frame: u64,
}

impl FontPickerState {
    fn reset(&mut self) {
        self.open = false;
        self.query.clear();
        self.focused_search = false;
        self.navigated = false;
        self.just_opened = false;
        self.generation = self.generation.wrapping_add(1);
    }
}

enum FontListAction {
    None,
    Closed,
    Picked(String),
}

struct FontRows<'a> {
    items: &'a [(&'a str, &'a str)],
    filtered: &'a [usize],
}

impl craft::behavior::DisplayOrder<usize> for FontRows<'_> {
    fn len(&self) -> usize {
        self.filtered.len()
    }

    fn key(&self, at: usize) -> usize {
        self.filtered[at]
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        self.filtered.iter().position(|entry| entry == key)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.items.get(self.filtered[at]).map(|(_, label)| std::borrow::Cow::Borrowed(*label))
    }
}

impl craft::behavior::ItemSource<usize> for FontRows<'_> {}

/// Ranks font entries against `query`, listing names that start with or contain the whole typed
/// text (case-insensitively) ahead of multi-word matches.
fn filter_fonts(items: &[(&str, &str)], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return (0..items.len()).collect();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    let mut all_words = Vec::new();
    for (i, (family, label)) in items.iter().enumerate() {
        let lf = family.to_lowercase();
        let ll = label.to_lowercase();
        if lf.starts_with(&q) || ll.starts_with(&q) {
            starts.push(i);
        } else if lf.contains(&q) || ll.contains(&q) {
            contains.push(i);
        } else if words.len() > 1 && words.iter().all(|w| lf.contains(w) || ll.contains(w)) {
            all_words.push(i);
        }
    }
    starts.extend(contains);
    starts.extend(all_words);
    starts
}

fn font_query_stamp(query: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let mut hasher = DefaultHasher::new();
    query.trim().hash(&mut hasher);
    hasher.finish()
}

/// The font list: the installed families, with a search field; returns whether a family was picked
/// or the list closed by keyboard without a change. `font` is the selection's inline font, `base`
/// the one shown without it.
fn font_list(ui: &mut egui::Ui, font: Option<&str>, base: &str) -> FontListAction {
    use craft::behavior::{Selection, overlay::MinWidth};
    use craft::ui::buttons::ButtonFrame;
    use craft::ui::contract::{CollectionEvent, LeadOnOpen, LeadSource, PopupKind, ShowCollection as _};
    use craft::ui::controls::disclosure::DisclosureGlyph;
    use craft::ui::list::{List, ListRow};
    use craft::ui::popover::PopupList;
    use craft::ui::runtime::focus::{self, FocusTarget};
    use craft::ui::runtime::keys::{Intent, intents_of, settle};
    use craft::ui::text::TextField;

    let families = mtext_font_families(ui.ctx());
    let raw = font.unwrap_or(base);
    let matched = families.iter().position(|f| f.eq_ignore_ascii_case(raw));
    let shown =
        if matched.is_some() || cadcraft_fonts::ttf::available(raw) { raw.to_string() } else { crate::tf!("{font} (not installed)", font = raw) };
    let state_id = ui.scope_id().with("mtext_font_picker");
    let frame = ui.ctx().cumulative_frame_nr();
    let mut state = ui.data(|d| d.get_temp::<FontPickerState>(state_id)).unwrap_or_default();
    if state.open && state.last_frame.saturating_add(1) < frame {
        state.reset();
    }
    let real = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx());
    let mut action = FontListAction::None;

    let mut button = Button::new(crate::tl!("Font"))
        .id_salt("mtext_font")
        .painted(shown.clone())
        .tooltip(shown.clone())
        .frame(ButtonFrame::Dropdown)
        .trailing_icon(DisclosureGlyph::dropdown())
        .popup(PopupKind::Listbox)
        .expanded(state.open);
    let height = button.measure_in(ui, craft::behavior::Proposal::Ideal).y;
    let (_, rect) = ui.allocate_space(vec2(120.0, height));
    let opener = button.show_at(ui, rect);
    ui.ctx().accesskit_node_builder(opener.response.id, |node| {
        node.set_role(egui::accesskit::Role::ComboBox);
        node.set_value(shown.clone());
    });

    if real {
        let id = Some(opener.response.id);
        let mut intents = intents_of(ui.ctx(), id, false);
        let alt_down = !state.open && intents.take(Intent::Open);
        if alt_down {
            settle(ui.ctx(), id, &intents);
        }
        if opener.clicked() || alt_down {
            if state.open {
                state.reset();
                action = FontListAction::Closed;
            } else {
                state.open = true;
                state.query.clear();
                state.focused_search = false;
                state.navigated = false;
                state.just_opened = true;
            }
        }
    }

    let was_open = state.open;
    let mut open = state.open;
    let mut close_popup = false;
    let list_id = opener.response.id.with(("mtext_font_list", state.generation));
    let popup = PopupList::new(crate::tl!("Font"), Bind::bound(&mut open))
        .id_salt(("mtext_font_popup", state.generation))
        .opened_by(&opener.response)
        .list(list_id)
        .overlay(|o| o.min_width(MinWidth::Points(220.0)))
        .show(ui, |ui, _| {
            if !was_open {
                return;
            }
            let before_query = state.query.clone();
            let search = TextField::search(crate::tl!("Search fonts"), Bind::bound(&mut state.query))
                .id_salt(("mtext_font_search", state.generation))
                .placeholder(crate::tl!("Search fonts"))
                .drives(list_id)
                .sizing(Sizing::FillWidth)
                .show(ui);
            if real {
                if focus::is_focused(ui.ctx(), search.response.id) {
                    state.focused_search = true;
                } else if !state.focused_search && !state.just_opened {
                    focus::request(ui.ctx(), FocusTarget::Id(search.response.id));
                }
                if search.escaped {
                    close_popup = true;
                    action = FontListAction::Closed;
                }
                if state.query != before_query && state.query.trim().is_empty() {
                    state.navigated = false;
                }
            }
            let missing = matched.is_none() && !raw.is_empty();
            let mut items = Vec::with_capacity(families.len() + usize::from(missing));
            if missing {
                items.push((raw, shown.as_str()));
            }
            items.extend(families.iter().map(|family| (family.as_str(), family.as_str())));
            let current_idx = matched.or(missing.then_some(0));
            let filtered = filter_fonts(&items, &state.query);
            let searching = !state.query.trim().is_empty();
            let source = FontRows { items: &items, filtered: &filtered };
            let selection = if searching { Selection::default() } else { current_idx.map_or_else(Selection::default, Selection::single) };
            let mut list = List::<usize>::options(crate::tl!("Font"))
                .id(list_id)
                .empty(crate::tl!("Nothing found"))
                .selection(Bind::given(selection))
                .lead_on_open(LeadOnOpen::First)
                .rows_stamp(font_query_stamp(&state.query));
            if !searching
                && state.just_opened
                && let Some(cur) = current_idx
            {
                list = list.reveal(cur);
            }
            let out = list.show_items(ui, &source, &mut |key, _| {
                let (_, label) = &items[*key];
                ListRow::new((*label).to_owned()).option().check(current_idx == Some(*key))
            });
            if real {
                let arrow_pressed = ui.input(|i| {
                    i.key_pressed(egui::Key::ArrowDown)
                        || i.key_pressed(egui::Key::ArrowUp)
                        || i.key_pressed(egui::Key::PageDown)
                        || i.key_pressed(egui::Key::PageUp)
                });
                if arrow_pressed {
                    state.navigated = true;
                }
                let mut activated = None;
                for event in out.events {
                    match event {
                        CollectionEvent::LeadMoved { by: LeadSource::Keys, .. } => {
                            state.navigated = true;
                        }
                        CollectionEvent::Activate(key) => {
                            activated = Some(key);
                        }
                        _ => {}
                    }
                }
                if let Some(key) = activated {
                    let by_click = out.activation_clicks > 0;
                    close_popup = true;
                    if by_click || searching || state.navigated {
                        if let Some((family, _)) = items.get(key) {
                            action = FontListAction::Picked((*family).to_owned());
                        }
                    } else {
                        action = FontListAction::Closed;
                    }
                }
            }
        });

    if real {
        if close_popup {
            open = false;
            craft::ui::runtime::overlay::close_popups(ui.ctx());
        }
        let escaped_close = popup.output.closed == Some(craft::ui::runtime::overlay::CloseReason::Escape);
        if was_open && (!open || popup.output.closed.is_some()) {
            state.reset();
            if escaped_close && matches!(action, FontListAction::None) {
                action = FontListAction::Closed;
            }
            ui.ctx().request_repaint();
        } else {
            state.open = open;
            if state.just_opened {
                state.just_opened = false;
                ui.ctx().request_repaint();
            }
        }
        state.last_frame = frame;
        ui.data_mut(|d| d.insert_temp(state_id, state));
    }
    action
}

/// MTEXT formatting toolbar for the current selection: font, height, bold/italic/underline/overline, colour, alignment, lists, tab, degree/plus-minus and Diameter. Font, bold/italic/underline/overline, ByLayer/object/palette colour, alignment, list, tab and special-character changes refocus the editor; height and custom RGB colour changes do not.
fn toolbar(ui: &mut egui::Ui, st: &mut State, base_h: f64) {
    let cur = current(st);
    let range = st.sel.0.min(st.sel.1)..st.sel.0.max(st.sel.1);
    let mut refocus = false;
    ui.horizontal_wrapped(|ui| {
        ui.add_space(4.0);
        // Font
        match font_list(ui, cur.font.as_deref(), &st.fmt.base_font) {
            FontListAction::Picked(fam) => {
                change(st, |c| c.font = Some(fam.clone()));
                refocus = true;
            }
            FontListAction::Closed => {
                refocus = true;
            }
            FontListAction::None => {}
        }
        // Height
        let mut h = cur.height.unwrap_or(base_h);
        if height_field(ui, &mut h, base_h) {
            let none = (h - base_h).abs() < 1e-9;
            change(st, |c| {
                c.height = (!none).then_some(h);
                c.height_rel = None;
            });
        }
        Divider::vertical().show(ui);
        for (flag, icon, tip) in [
            (Flag::Bold, IconSpec::svg(IconId::new("text_bold")), crate::tl!("Bold")),
            (Flag::Italic, IconSpec::svg(IconId::new("text_italic")), crate::tl!("Italic")),
            (Flag::Underline, IconSpec::svg(IconId::new("text_underline")), crate::tl!("Underline")),
            (Flag::Overline, IconSpec::glyph(&FormattingIcon::Overline), crate::tl!("Overline")),
        ] {
            if formatting_button(ui, icon, tip, Some(flag_of(&cur, flag))) {
                toggle(st, flag);
                refocus = true;
            }
        }
        // Colour
        let swatch_default = ui.visuals().text_color();
        let swatch = run_color32(cur.color, swatch_default);
        let opener = IconButton::new(IconSpec::glyph(&FormattingIcon::Color(swatch)))
            .label(crate::tl!("Text color"))
            .tooltip(crate::tl!("Text color"))
            .show(ui)
            .response;
        craft::ui::popover::Popover::new(crate::tl!("Text color"), Bind::kept())
            .id_salt("mtext_color")
            .overlay(|overlay| overlay.opened_by(&opener, craft::ui::contract::Trigger::Click))
            .show(ui, |ui, _| {
                if Button::new(crate::tl!("ByLayer")).show(ui).clicked() {
                    change(st, |c| c.color = Some(MTextColor::Aci(256)));
                    refocus = true;
                    craft::ui::runtime::overlay::close_popups(ui.ctx());
                }
                if Button::new(crate::tl!("Object color")).show(ui).clicked() {
                    change(st, |c| c.color = None);
                    refocus = true;
                    craft::ui::runtime::overlay::close_popups(ui.ctx());
                }
                ui.horizontal(|ui| {
                    for v in SWATCHES {
                        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        let color = color32(MTextColor::Aci(v));
                        let swatch = craft::ui::choice::Swatch::new(format!("ACI {v}"), craft::theme::Srgba::from(color)).show_at(ui, r);
                        if swatch.clicked {
                            change(st, |c| c.color = Some(MTextColor::Aci(v)));
                            refocus = true;
                            craft::ui::runtime::overlay::close_popups(ui.ctx());
                        }
                    }
                });
                let [r, g, b] = picker_rgb(cur.color, swatch_default);
                if let Some(rgb) = crate::layers::true_color(ui, Color32::from_rgb(r, g, b), None) {
                    let v = (u32::from(rgb.r()) << 16) | (u32::from(rgb.g()) << 8) | u32::from(rgb.b());
                    change(st, |c| c.color = Some(MTextColor::Rgb(v)));
                }
            });
        Divider::vertical().show(ui);
        // Paragraph alignment
        let para = st.fmt.para(st.fmt.paragraph_of(range.start));
        for (al, icon, tip) in [
            (ParaAlign::Left, "align_left", crate::tl!("Left")),
            (ParaAlign::Center, "align_center", crate::i18n::justify("Center")),
            (ParaAlign::Right, "align_right", crate::tl!("Right")),
            (ParaAlign::Justify, "align_justify", crate::tl!("Justify")),
        ] {
            let on = para.align == al;
            if formatting_button(ui, IconSpec::svg(IconId::new(icon)), tip, Some(on)) {
                st.fmt.edit_paras(range.clone(), |p| p.align = if on { ParaAlign::Default } else { al });
                refocus = true;
            }
        }
        Divider::vertical().show(ui);
        // Lists and special characters
        if formatting_button(ui, IconSpec::svg(IconId::new("list")), crate::tl!("Bulleted list"), None) {
            st.fmt.make_list(range.clone(), ListStyle::Bullet, 3.0 * base_h);
            refocus = true;
        }
        if formatting_button(ui, IconSpec::svg(IconId::new("list_numbered")), crate::tl!("Numbered list"), None) {
            st.fmt.make_list(range.clone(), ListStyle::Number, 3.0 * base_h);
            refocus = true;
        }
        if formatting_button(ui, IconSpec::glyph(&FormattingIcon::Tab), crate::tl!("Insert tab"), None) {
            insert(st, "\t");
            refocus = true;
        }
        for (glyph, tip, code) in [("°", crate::tl!("Degree"), "°"), ("±", crate::tl!("Plus/minus"), "±")] {
            if Button::new(glyph.to_string()).show(ui).response.on_hover_text(tip).clicked() {
                insert(st, code);
                refocus = true;
            }
        }
        if diameter_button(ui) {
            insert(st, "⌀");
            refocus = true;
        }
    });
    if refocus {
        // The text box takes the focus once it is drawn: a click here is outside it, and an Enter
        // that chose a font is not a line break.
        st.focused = false;
    }
}

/// The two drafting marks without a standard icon. Draw them directly so
/// they also work without a font containing combining marks.
#[derive(Hash)]
enum FormattingIcon {
    Overline,
    Color(Color32),
    Tab,
}

impl MemoProps for FormattingIcon {
    fn key(&self, key: &mut MemoKey) {
        key.feed_hash(self);
    }
}

impl Glyph for FormattingIcon {
    fn paint(&self, painter: &egui::Painter, _tokens: &UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        let c = rect.center();
        let stroke = Stroke::new(1.2, color);
        match self {
            Self::Color(ink) => {
                painter.text(c - vec2(0.0, 2.0), Align2::CENTER_CENTER, "A", crate::theme::body(), color);
                painter.rect_filled(Rect::from_center_size(c + vec2(0.0, 6.0), vec2(14.0, 3.0)), 0.5, *ink);
            }
            Self::Overline => {
                painter.circle_stroke(c + vec2(0.0, 1.5), 4.7, stroke);
                painter.line_segment([c + vec2(-5.0, -6.0), c + vec2(5.0, -6.0)], stroke);
            }
            Self::Tab => {
                for [a, b] in [
                    [vec2(-7.0, 0.0), vec2(4.0, 0.0)],
                    [vec2(0.0, -4.0), vec2(4.0, 0.0)],
                    [vec2(0.0, 4.0), vec2(4.0, 0.0)],
                    [vec2(7.0, -5.0), vec2(7.0, 5.0)],
                ] {
                    painter.line_segment([c + a, c + b], stroke);
                }
            }
        }
    }
}

fn formatting_button(ui: &mut egui::Ui, icon: IconSpec<'_>, label: &str, selected: Option<bool>) -> bool {
    let button = IconButton::new(icon).label(label.to_owned()).tooltip(label.to_owned());
    let button = if let Some(on) = selected { button.selected(on) } else { button };
    button.show(ui).clicked()
}

/// The MTEXT toolbar's height field. It has no visible caption, so the AccessKit label carries
/// the meaning of its hover tooltip; a tooltip alone leaves an unnamed spin button.
fn height_field(ui: &mut egui::Ui, height: &mut f64, base_h: f64) -> bool {
    NumberField::named(crate::tl!("Text height"), Bind::bound(height))
        .step(base_h * 0.02)
        .scrub_step(base_h * 0.02)
        .step_keeps_decimals()
        .range(base_h * 0.05..=base_h * 50.0)
        .max_decimals(4)
        .sizing(Sizing::Content)
        .fit(NumberFit::Value)
        .show(ui)
        .edit
        .response
        .on_hover_text(crate::tl!("Text height"))
        .changed()
}

/// The MTEXT Diameter button. U+2300 is absent from every bundled face (including the
/// monochrome and emoji fallbacks) and the web build has no system fonts, so the sign is painted
/// rather than shaped from text. The semantic button name keeps the glyph-only control
/// discoverable to accessibility tools.
fn diameter_button(ui: &mut egui::Ui) -> bool {
    let resp = Button::new(" ").show(ui).response.on_hover_text(crate::tl!("Diameter"));
    let color = if resp.enabled() { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    let stroke = Stroke::new(1.4, color);
    let center = resp.rect.center();
    let radius = resp.rect.height() * 0.3;
    let diagonal = radius * std::f32::consts::FRAC_1_SQRT_2;
    let painter = ui.painter();
    painter.circle_stroke(center, radius, stroke);
    painter.line_segment([center + vec2(-diagonal, diagonal), center + vec2(diagonal, -diagonal)], stroke);
    // Name the node directly as well as through `WidgetInfo`: on a clicked frame `widget_info`
    // emits an output event and does not update the AccessKit node, which would leave the
    // glyph-only button unnamed for that frame.
    let resp = resp.accessible_name(crate::tl!("Diameter"));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), crate::tl!("Diameter")));
    resp.clicked()
}

/// Insert `s` at the caret (over the selection).
fn insert(st: &mut State, s: &str) {
    let (a, b) = (st.sel.0.min(st.sel.1), st.sel.0.max(st.sel.1));
    let chars: Vec<char> = st.fmt.text().chars().collect();
    let new: String = chars.iter().take(a).chain(s.chars().collect::<Vec<_>>().iter()).chain(chars.iter().skip(b)).collect();
    if st.fmt.set_text(&new, &st.typing.clone()) {
        let at = a + s.chars().count();
        st.sel = (at, at);
        st.typing_at = at;
        st.caret = Some(at);
    }
}

/// The ruler: `px` points per text height (`base_h` drawing units); paragraph indents and tab
/// stops are in drawing units, as `\p` codes are.
fn ruler(ui: &mut egui::Ui, st: &mut State, px: f32, width: f32, base_h: f64) {
    let t = Tokens::get();
    let range = st.sel.0.min(st.sel.1)..st.sel.0.max(st.sel.1);
    let p = st.fmt.para(st.fmt.paragraph_of(range.start));
    let (rect, bg) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.control);
    let tick = |u: f64| rect.left() + (u as f32) * px;
    let x_of = |v: f64| tick(v / base_h);
    let units = (f64::from(width) / f64::from(px)).floor() as i32;
    for u in 0..=units.clamp(0, 400) {
        let x = tick(f64::from(u));
        let major = u % 5 == 0;
        painter.line_segment([pos2(x, rect.bottom() - if major { 7.0 } else { 3.0 }), pos2(x, rect.bottom())], Stroke::new(1.0, t.text_faint));
        if major && u > 0 {
            painter.text(pos2(x + 2.0, rect.top() + 1.0), Align2::LEFT_TOP, u.to_string(), FontId::proportional(8.0), t.text);
        }
    }
    let to_units = |x: f32| ((f64::from(x - rect.left()) / f64::from(px) / SNAP).round() * SNAP).clamp(0.0, 400.0) * base_h;
    // Tab stops: an L at the stop; a right-click removes one.
    for (pos, _kind) in &p.tabs {
        let x = x_of(*pos);
        painter.add(Shape::line(
            vec![pos2(x, rect.bottom() - 9.0), pos2(x, rect.bottom() - 2.0), pos2(x + 4.0, rect.bottom() - 2.0)],
            Stroke::new(1.5, t.accent),
        ));
    }
    let hover = bg.hover_pos();
    // Indent markers: the first line's above, the left indent's below.
    let first_abs = p.left + p.first;
    let mut drag = None;
    for (k, (u, up)) in [(first_abs, false), (p.left, true)].into_iter().enumerate() {
        let x = x_of(u);
        let y = if up { rect.bottom() - 1.0 } else { rect.top() + 1.0 };
        let dir = if up { -1.0 } else { 1.0 };
        let hit = Rect::from_center_size(pos2(x, y + dir * 4.0), vec2(10.0, 10.0));
        let r = ui.interact(hit, ui.scope_id().with(("mtext_indent", k)), Sense::drag());
        let col = if r.hovered() || r.dragged() { t.accent } else { t.icon };
        painter.add(Shape::convex_polygon(vec![pos2(x - 4.0, y), pos2(x + 4.0, y), pos2(x, y + dir * 8.0)], col, Stroke::NONE));
        if r.dragged()
            && let Some(m) = r.interact_pointer_pos()
        {
            drag = Some((k, to_units(m.x)));
        }
    }
    if let Some((k, u)) = drag {
        if k == 0 {
            st.fmt.set_indents(range.clone(), u - p.left, p.left);
        } else {
            st.fmt.set_indents(range.clone(), p.first, u);
        }
    } else if bg.clicked()
        && let Some(m) = hover
    {
        st.fmt.add_tab(range.clone(), to_units(m.x), TabKind::Left);
    } else if bg.secondary_clicked()
        && let Some(m) = hover
    {
        st.fmt.remove_tab(range, to_units(m.x), 0.6 * base_h);
    }
    bg.on_hover_text(crate::tl!("Click the ruler to add a tab stop, right-click to remove one"));
}

/// MTEXT editor area with the formatted preview; restores a pending caret position before laying text out with `base_h`, `px`, `width` and the theme tokens.
fn text_box(ui: &mut egui::Ui, st: &mut State, base_h: f64, px: f32, width: f32, t: &Tokens) {
    let id = edit_id();
    if let Some(at) = st.caret.take() {
        st.sel = (at, at);
        let mut s = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        s.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
        s.store(ui.ctx(), id);
    }
    let selected = st.sel;
    let fmt = st.fmt.clone();
    let default_color = t.text;
    let mut layouter = move |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| -> Arc<egui::Galley> {
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap;
        let s = text.as_str();
        let mut run = String::new();
        let mut cur: Option<CharFmt> = None;
        let flush = |job: &mut LayoutJob, run: &mut String, f: &CharFmt| {
            if run.is_empty() {
                return;
            }
            let size = f.height.map_or(px, |h| (px * (h / base_h) as f32).clamp(6.0, 120.0));
            let color = run_color32(f.color, default_color);
            job.append(
                run,
                0.0,
                TextFormat {
                    font_id: FontId::proportional(size),
                    color,
                    italics: f.italic,
                    underline: if f.underline { Stroke::new(1.0, color) } else { Stroke::NONE },
                    // The editor has one weight of each font: bold is shown wider.
                    extra_letter_spacing: if f.bold { size * 0.06 } else { 0.0 },
                    ..TextFormat::default()
                },
            );
            run.clear();
        };
        for (i, c) in s.chars().enumerate() {
            let f = fmt.fmt_at(i);
            if cur.as_ref() != Some(&f) {
                if let Some(p) = &cur {
                    flush(&mut job, &mut run, p);
                }
                cur = Some(f);
            }
            run.push(c);
        }
        if let Some(p) = &cur {
            flush(&mut job, &mut run, p);
        }
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let mut buf = st.fmt.text().to_string();
    let out = egui::TextEdit::multiline(&mut buf)
        .id(id)
        .desired_width(width)
        .desired_rows(5)
        .margin(egui::Margin::symmetric(4, 4))
        .lock_focus(true)
        .char_limit(cadcraft_engine::mtext_edit::MAX_CHARS)
        .layouter(&mut layouter)
        .show(ui);
    out.response.response.clone().accessible_name(crate::tl!("Text"));
    // The editor takes the focus on opening, after a toolbar button, while the text is empty, and
    // whenever nothing else has it or a press gave it to the drawing: a closed list, a pan, a height
    // entered. A field of the toolbar the user is in keeps it, and so does an open list.
    let ctx = ui.ctx();
    let free = !crate::framework::widget_has_keyboard(ctx);
    let left = !egui::Popup::is_any_open(ctx)
        && craft::ui::runtime::overlay::open_popups(ctx).is_empty()
        && (ctx.memory(|m| m.focused().is_none() || m.has_focus(crate::framework::drawing_id())) || ctx.input(|i| i.pointer.any_released()));
    if !out.response.has_focus() && (!st.focused || (free && (left || (buf.is_empty() && st.fmt.is_empty())))) {
        out.response.request_focus();
        // With the characters that were selected, which the box drops while it has no focus.
        if st.caret.is_none() {
            let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(selected.1), CCursor::new(selected.0))));
            state.store(ctx, id);
        }
        st.focused = true;
        return;
    }
    st.focused = true;
    if out.response.changed() {
        let typing = st.typing.clone();
        st.fmt.set_text(&buf, &typing);
    }
    if let Some(r) = out.cursor_range {
        let (a, b) = (r.primary.index.0, r.secondary.index.0);
        st.sel = (a, b);
        if a == b {
            if out.response.changed() {
                st.typing_at = a;
            } else if a != st.typing_at {
                // The caret moved: typing continues the formatting of the character before it.
                st.typing = st.fmt.fmt_at(a.saturating_sub(1));
                st.typing_at = a;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::Session;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use crate::Services;

    #[test]
    fn a_bylayer_run_shows_in_the_text_colour() {
        let text = Color32::from_rgb(0x1d, 0x23, 0x2b);
        assert_eq!(run_color32(Some(MTextColor::Aci(256)), text), run_color32(None, text));
        assert_ne!(run_color32(Some(MTextColor::Aci(1)), text), text);
    }

    /// The RGB picker starts from the swatch's colour: the text colour for a ByLayer or uncoloured run, not white.
    #[test]
    fn the_rgb_picker_starts_from_the_runs_shown_colour() {
        let text = Color32::from_rgb(0x1d, 0x23, 0x2b);
        assert_eq!(picker_rgb(Some(MTextColor::Aci(256)), text), [0x1d, 0x23, 0x2b]);
        assert_eq!(picker_rgb(None, text), [0x1d, 0x23, 0x2b]);
        assert_eq!(picker_rgb(Some(MTextColor::Rgb(0x10_20_30)), text), [0x10, 0x20, 0x30]);
    }

    /// The colour menu's ByLayer button writes `\C256;`, so the run takes the layer's colour, not the object's.
    #[test]
    fn the_bylayer_button_writes_aci_256() {
        let state = State {
            fmt: Formatted::from_contents(r"{\C5;A}B"),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 1),
            caret: None,
            focused: true,
            target: None,
        };
        let mut harness = Harness::builder()
            .with_max_steps(10)
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
            })
            .with_size(vec2(1100.0, 300.0))
            .build_ui_state(|ui, state| toolbar(ui, state, 2.5), state);
        harness.run();
        harness.get_by_role_and_label(Role::Button, "Text color").click();
        harness.run();
        harness.get_by_role_and_label(Role::Button, "ByLayer").click();
        harness.run();
        assert_eq!(harness.state().fmt.fmt_at(0).color, Some(MTextColor::Aci(256)));
        assert!(harness.state().fmt.to_contents().contains(r"\C256;"), "{}", harness.state().fmt.to_contents());
    }

    /// The colour menu's Object color button clears a run's inline colour, so it follows the object's colour again. There is no ByBlock button: no inline colour is not ByBlock.
    #[test]
    fn the_object_color_button_clears_the_inline_colour() {
        let state = State {
            fmt: Formatted::from_contents(r"{\C1;A}B"),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 1),
            caret: None,
            focused: true,
            target: None,
        };
        let mut harness = Harness::builder()
            .with_max_steps(10)
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
            })
            .with_size(vec2(1100.0, 300.0))
            .build_ui_state(|ui, state| toolbar(ui, state, 2.5), state);
        harness.run();
        harness.get_by_role_and_label(Role::Button, "Text color").click();
        harness.run();
        assert!(harness.query_by_label("ByBlock").is_none(), "no ByBlock button");
        harness.get_by_role_and_label(Role::Button, "Object color").click();
        harness.run();
        assert_eq!(harness.state().fmt.fmt_at(0).color, None);
        assert!(!harness.state().fmt.to_contents().contains(r"\C"), "{}", harness.state().fmt.to_contents());
    }

    /// Clicking Diameter inserts U+2300 into both the formatted text and `to_contents()`, selects it, and leaves no unnamed widget.
    #[test]
    fn diameter_insertion_keeps_real_text_and_renders_without_optional_fonts() {
        let state = State {
            fmt: Formatted::default(),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 0),
            caret: None,
            focused: false,
            target: None,
        };
        let mut harness = Harness::builder()
            .with_size(vec2(1100.0, 300.0))
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                install_diameter_glyph(ctx);
            })
            .build_ui_state(
                |ui, state| {
                    toolbar(ui, state, 2.5);
                    text_box(ui, state, 2.5, 20.0, 1000.0, &Tokens::get());
                },
                state,
            );
        harness.run();
        harness.get_by_role_and_label(Role::Button, "Diameter").click();
        harness.run();
        assert_eq!(harness.state().fmt.text(), "⌀");
        assert_eq!(harness.state().fmt.to_contents(), "⌀");
        assert_eq!(harness.state().sel, (1, 1));
        assert!(harness.unnamed_widgets().is_empty());
    }

    /// With the text empty, a click on the height field keeps the focus there; the editor doesn't
    /// take it back.
    #[test]
    fn an_empty_editor_leaves_the_focus_on_the_height_field() {
        let state = State {
            fmt: Formatted::default(),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 0),
            caret: None,
            focused: false,
            target: None,
        };
        let mut harness = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(1100.0, 300.0)).build_ui_state(
            |ui, state| {
                toolbar(ui, state, 2.5);
                text_box(ui, state, 2.5, 20.0, 1000.0, &Tokens::get());
            },
            state,
        );
        harness.run();
        assert!(harness.ctx.memory(|m| m.has_focus(edit_id())), "the editor opens with the focus");
        harness.get_by_role_and_label(Role::SpinButton, "Text height").click();
        harness.run();
        harness.run();
        assert!(!harness.ctx.memory(|m| m.has_focus(edit_id())), "the height field keeps the focus");
    }

    /// The ten toolbar controls listed in the test are found by semantic name under the harness's default bundled fonts, and no toolbar widget is unnamed.
    #[test]
    fn the_whole_toolbar_uses_bundled_glyphs_and_names_its_controls() {
        let mut state = State {
            fmt: Formatted::default(),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 0),
            caret: None,
            focused: false,
            target: None,
        };
        let mut harness = Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(vec2(1100.0, 120.0))
            .build_ui(move |ui| toolbar(ui, &mut state, 2.5));
        harness.run();
        for name in [
            "Bold",
            "Italic",
            "Underline",
            "Overline",
            "Left",
            "Center",
            "Right",
            "Justify",
            "Bulleted list",
            "Numbered list",
            "Insert tab",
            "Diameter",
            "Text color",
            "Font",
        ] {
            assert!(harness.query_by_label(name).is_some(), "missing semantic control {name}");
        }
        assert!(harness.unnamed_widgets().is_empty(), "unnamed controls: {:?}", harness.unnamed_widgets());
    }

    /// Strict bundled-font and accessibility regression for the glyph-only Diameter button: the
    /// test context uses egui's bundled faces only (no `theme::install_fonts` system prepend),
    /// and the harness panics on a missing glyph by default. The sign must be painted, not
    /// shaped from U+2300.
    #[test]
    fn diameter_button_is_painted_and_named_under_bundled_fonts() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Panic);
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(120.0, 60.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            diameter_button(ui);
        });
        out.textures_delta.clear();
        let mut text = String::new();
        let (mut circle, mut slash) = (false, false);
        for shape in &out.shapes {
            match &shape.shape {
                Shape::Circle(_) => circle = true,
                Shape::LineSegment { .. } => slash = true,
                Shape::Text(t) => text.push_str(&t.galley.job.text),
                _ => {}
            }
        }
        assert!(circle, "the diameter sign's circle is painted");
        assert!(slash, "the diameter sign's slash is painted");
        assert!(!text.contains('\u{2300}'), "U+2300 must not be shaped from a font: {text:?}");

        let mut harness = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(240.0, 80.0)).build_ui(|ui| {
            diameter_button(ui);
        });
        harness.run();
        let button = harness.get_by_label("Diameter");
        assert_eq!(button.accesskit_node().role(), Role::Button);
        assert!(harness.unnamed_widgets().is_empty(), "unnamed controls: {:?}", harness.unnamed_widgets());
    }

    #[test]
    fn font_button_keeps_its_width_and_alt_down_opens_search() {
        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(600.0, 450.0)).build_ui_state(
            |ui, (family, height): &mut (String, f64)| {
                ui.horizontal(|ui| {
                    font_list(ui, Some(family.as_str()), "Arial");
                    height_field(ui, height, 2.5);
                });
            },
            (String::from("Arial"), 2.5_f64),
        );
        h.run_steps(3);
        let width = h.get_by_role_and_label(Role::ComboBox, "Font").rect().width();
        h.state_mut().0 = "A family name much longer than the available space".into();
        h.run_steps(2);
        let opener = h.get_by_role_and_label(Role::ComboBox, "Font");
        assert_eq!(opener.rect().width(), width);
        assert_eq!(width, 120.0);
        opener.focus();
        h.run_steps(2);
        // Installed system fonts may include scripts absent from the bundled fallback faces.
        h.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
        h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowDown);
        h.run_steps(5);
        let search = h.get_by_role_and_label(Role::TextInput, "Search fonts");
        assert!(search.rect().is_positive());
        assert!(search.is_focused(), "Search fonts has focus before Tab");
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        assert!(h.query_by_label("Search fonts").is_none(), "Tab closes the font list");
        assert!(craft::ui::runtime::overlay::open_popups(&h.ctx).is_empty(), "Tab closes the font popup");
        assert!(h.get_by_role_and_label(Role::SpinButton, "Text height").is_focused(), "Tab moves focus to Text height");
    }

    /// The height DragValue has no visible caption, so its AccessKit label must be set explicitly.
    /// Bundled fonts only: no system face can mask a missing glyph in the harness.
    #[test]
    fn height_field_is_named_for_accessibility_under_bundled_fonts() {
        let mut harness = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(360.0, 80.0)).build_ui(|ui| {
            let mut height = 2.5;
            height_field(ui, &mut height, 2.5);
        });
        harness.run();
        let field = harness.get_by_role_and_label(Role::SpinButton, "Text height");
        assert_eq!(field.accesskit_node().label().as_deref(), Some("Text height"));
        assert!(harness.unnamed_widgets().is_empty(), "unnamed controls: {:?}", harness.unnamed_widgets());
    }

    #[test]
    fn height_field_steps_by_two_percent_of_base_height_on_up_and_down() {
        let mut harness = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(360.0, 80.0)).build_ui_state(
            |ui, height: &mut f64| {
                height_field(ui, height, 0.2);
            },
            0.2_f64,
        );
        harness.run();
        harness.get_by_role_and_label(Role::SpinButton, "Text height").focus();
        harness.run_steps(2);
        harness.key_press(egui::Key::ArrowUp);
        harness.run_steps(2);
        assert!((*harness.state() - 0.204).abs() < 1e-6, "Up from 0.2 should step by 0.004 to 0.204, got {}", *harness.state());
        harness.key_press(egui::Key::ArrowDown);
        harness.run_steps(2);
        assert!((*harness.state() - 0.2).abs() < 1e-6, "Down from 0.204 should step back to 0.2, got {}", *harness.state());
    }

    #[test]
    fn editor_opens_only_for_mtext_text_entry_and_finishes_with_formatted_contents() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        let frame = |app: &mut CadApp| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| show(app, ui.ctx()));
                out.textures_delta.clear();
            }
        };
        frame(&mut app);
        assert!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).is_none());
        app.start("mtext");
        assert!(app.session.editing_mtext().is_none(), "no box yet");
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(1.0, 1.0))).unwrap();
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(6.0, 0.0))).unwrap();
        let m = app.session.editing_mtext().expect("box known");
        assert!((m.width - 5.0).abs() < 1e-9, "{}", m.width);
        frame(&mut app);
        let mut st = ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open");
        st.fmt.set_text("hello", &CharFmt::default());
        st.fmt.toggle(0..5, Flag::Bold);
        let contents = st.fmt.to_contents();
        app.session.input(cadcraft_engine::Input::Text(contents.clone())).unwrap();
        app.session.input(cadcraft_engine::Input::Enter).unwrap();
        let d = app.session.doc().unwrap();
        let found = d.model.iter().any(|e| matches!(&e.kind, cadcraft_engine::doc::EntityKind::MText(m) if m.contents == contents));
        assert!(found, "{contents}");
    }

    /// #842: TEXTEDIT on an existing MTEXT (what a double-click starts) opens it in the editor
    /// with its text and formats; finishing writes the edited contents back to that MTEXT.
    /// TEXTEDIT moving on to another MTEXT between two frames (Enter keeps the first, a point picks
    /// the next) opens the next one with its own text, never the first one's.
    #[test]
    fn textedit_on_the_next_mtext_does_not_keep_the_first_ones_text() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        let frame = |app: &mut CadApp| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| show(app, ui.ctx()));
                out.textures_delta.clear();
            }
        };
        app.run("mtext", serde_json::json!({ "at": [0, 20], "text": "first one", "height": 2.5, "width": 20 })).unwrap();
        app.run("mtext", serde_json::json!({ "at": [0, 60], "text": "second one", "height": 2.5, "width": 20 })).unwrap();
        app.start("textedit");
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(1.0, 19.0))).unwrap();
        frame(&mut app);
        assert_eq!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open").fmt.text(), "first one");
        // Both inputs between two frames: the first MTEXT kept as it is, then the second picked.
        app.session.input(cadcraft_engine::Input::Enter).unwrap();
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(1.0, 59.0))).unwrap();
        assert!(app.session.editing_mtext().is_some_and(|m| m.contents.contains("second")), "TEXTEDIT is on the second MTEXT");
        frame(&mut app);
        assert_eq!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open").fmt.text(), "second one");
    }

    #[test]
    fn textedit_opens_an_existing_mtext_with_its_contents() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        let frame = |app: &mut CadApp| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| show(app, ui.ctx()));
                out.textures_delta.clear();
            }
        };
        app.run("mtext", serde_json::json!({ "at": [0, 20], "text": "{\\fArial|b1;first}\\Psecond", "height": 2.5, "width": 20 })).unwrap();
        let h = app.session.doc().unwrap().model.last().unwrap().handle;
        app.start("textedit");
        let at = cadcraft_geom::Vec2::new(1.0, 19.0);
        app.session.input(cadcraft_engine::Input::Point(at)).unwrap();
        let m = app.session.editing_mtext().expect("an MTEXT to edit");
        assert!(m.contents.contains("second"), "{}", m.contents);
        frame(&mut app);
        let st = ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open");
        assert_eq!(st.fmt.text(), "first\nsecond");
        assert!(st.fmt.fmt_at(0).bold && !st.fmt.fmt_at(7).bold, "formats kept");
        let mut st = st;
        st.fmt.set_text("first\nsecond\nthird", &CharFmt::default());
        app.session.input(cadcraft_engine::Input::Text(st.fmt.to_contents())).unwrap();
        frame(&mut app);
        assert!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).is_none(), "editor closed");
        match &app.session.doc().unwrap().entity(h).unwrap().kind {
            cadcraft_engine::doc::EntityKind::MText(m) => assert!(m.contents.contains("third") && m.contents.contains("b1"), "{}", m.contents),
            _ => panic!(),
        }
    }

    /// A multileader's text with a relative height code (`\H2x;`) opens in the editor at twice
    /// its text height, so saving it back keeps the bigger letters.
    #[test]
    fn a_relative_height_in_a_multileaders_text_is_kept() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        let frame = |app: &mut CadApp| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| show(app, ui.ctx()));
                out.textures_delta.clear();
            }
        };
        app.run("mleader", serde_json::json!({ "points": [[16, -10], [20, -5]], "text": "{\\H2x;big} small" })).unwrap();
        let (at, height) = app
            .session
            .doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| {
                if let cadcraft_engine::doc::EntityKind::MLeader(m) = &e.kind { m.text.as_ref().map(|t| (t.insert.xy(), t.height)) } else { None }
            })
            .unwrap();
        app.start("textedit");
        app.session.input(cadcraft_engine::Input::Point(at + cadcraft_geom::Vec2::new(0.5, -0.05))).unwrap();
        assert!(app.session.editing_mtext().is_some(), "the multileader's text is being edited");
        frame(&mut app);
        let st = ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open");
        assert_eq!(st.fmt.text(), "big small");
        let big = st.fmt.fmt_at(0).height.expect("the relative height is kept");
        assert!((big - 2.0 * height).abs() < 1e-9, "{big} for a {height} text");
        assert_eq!(st.fmt.fmt_at(5).height, None, "the rest keeps the text's height");
    }

    /// A Thai MTEXT, which the canvas draws from a Thai fallback font, opens in the editor in
    /// letters, not boxes: the app's interface fonts take the face drawing text takes for a
    /// character they lack. Both interface families do, so Thai typed at the command line or in a
    /// layer name (proportional) and a FIND result (monospace) are letters too (#2949). Runs where
    /// a Thai face is found (CI embeds craft-fonts' Noto Sans Thai).
    #[test]
    fn thai_text_opens_in_the_editor_without_boxes() {
        let thai = "แบบขยายผนังห้องน้ำ ชั้นที่ ๒";
        let letters: Vec<char> = thai.chars().filter(|c| !c.is_whitespace()).collect();
        if letters.iter().any(|c| cadcraft_fonts::ttf::fallback_for(*c).is_none()) {
            return;
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("mtext", serde_json::json!({ "at": [0, 20], "text": thai, "height": 2.5, "width": 40 })).unwrap();
        app.start("textedit");
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(1.0, 19.0))).unwrap();
        // Real app frames: the fonts are the ones the app installs.
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
        for _ in 0..2 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                app.logic(ui.ctx());
                app.ui(ui);
            });
            out.textures_delta.clear();
        }
        assert_eq!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open").fmt.text(), thai);
        let mut missing = Vec::new();
        ctx.fonts_mut(|f| {
            for font in [FontId::proportional(MIN_PX), FontId::monospace(MIN_PX)] {
                missing.extend(letters.iter().filter(|c| !f.has_glyph(&font, **c)).map(|c| format!("{:?} {c}", font.family)));
            }
        });
        assert!(missing.is_empty(), "drawn as boxes: {missing:?}");
    }
}
