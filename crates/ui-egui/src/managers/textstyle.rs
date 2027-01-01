//! The Text Style dialog (STYLE): the drawing's text styles (all, or those in use) with a
//! preview, Set Current, New, Rename and Delete; the selected style's font by family and style
//! from the installed fonts, its height (the paper height of an annotative style) and its
//! effects. Edits wait for Apply, and leaving a style with edits not applied asks first, as
//! AutoCAD does.

use craft::behavior::ColumnWidth;
use craft::theme::variant::Tone;
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cadcraft_engine::doc::{Common, Drawing, EntityKind, Space, Text, TextStyle};
use cadcraft_fonts::BUILTIN_FONT;
use cadcraft_fonts::ttf::FontEntry;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show, ShowContainer, TooltipSpec};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text as UiText};
use craft::ui::menu::MenuItem;
use craft::ui::pickers::Select;
use craft::ui::runtime::focus::{self, FocusRequest, FocusTarget};
use craft::ui::runtime::overlay::{self, CloseReason};
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use egui::vec2;
use serde_json::{Value, json};

use crate::CadApp;
use crate::icons::{self, Icon};
use crate::parametric::retained_expr_commit;
use crate::theme::Tokens;

const STATE: &str = "textstyle_dialog";

/// What waits for an answer about edits not applied yet.
#[derive(Clone, PartialEq)]
enum After {
    Select(String),
    /// Make this style current (the chosen one, or the row whose menu was used).
    SetCurrent(String),
    New,
    Close,
}

#[derive(Clone, Default)]
struct State {
    /// The drawing whose pending edits and field buffers this state belongs to.
    doc_uid: u64,
    /// The style chosen in the list.
    selected: String,
    in_use_only: bool,
    /// The chosen style as edited, until Apply (`None`: no edits).
    edit: Option<TextStyle>,
    /// The style as it was when the first edit began: Apply sends only what differs from it, so a
    /// change made to another field by another route meanwhile is not written back over.
    base: TextStyle,
    /// Why the last entry in a number field was refused, shown until the next one is accepted.
    bad_input: Option<String>,
    /// In-progress text, even when the numeric editors are not being drawn.
    numbers: NumberBuffers,
    /// Asking whether to apply the edits before doing this.
    confirm: Option<After>,
    /// The name being typed for New.
    new_name: Option<String>,
    /// (style, new name) while renaming.
    renaming: Option<(String, String)>,
    /// Use Big Font ticked while no big font is named yet.
    big_font_on: bool,
    /// The control to take the focus on the next frame: the dialog has just opened, or its page changed.
    take_focus: bool,
    /// What had the focus when the dialog opened, to give it back when the dialog closes.
    focus_before: Option<egui::Id>,
    /// The pass that last drew the current surface: a gap means it was hidden or replaced.
    last_pass: Option<u64>,
    /// The dialog's window layer, to tell whether the focus or a click is in it.
    layer: Option<egui::LayerId>,
    /// Docked bodies can share a layer with the drawing and other panels.
    bounds: Option<egui::Rect>,
    /// Root of the panel's widget subtree in its last pass.
    panel_root: Option<egui::Id>,
    in_panel: bool,
    /// Whether the keys are the dialog's: the focus is in it, or was and nothing has taken it.
    /// egui drops the focus when an Escape arrives, before this code runs, when a control goes
    /// away and on a click on blank space; a list or menu holds it for a while. So only the focus
    /// moving to another window, or a click outside, takes the keys away. Then an Escape for a
    /// command running in the drawing is left to it.
    has_keys: bool,
    /// Whether a popup was open at the end of the pass before: a menu that an Escape closes
    /// earlier in the same pass is then still counted as open.
    popup_was: bool,
    /// The control of the dialog that last had the focus, to give it back when a list or menu
    /// opened from the dialog closes.
    last_focus: Option<egui::Id>,
    /// The control a closed list or menu owes the focus, with the pass it closed in.
    restore_to: Option<(egui::Id, u64)>,
    /// The pass a popup last closed in by a key: for a pass or two its item still looks focused.
    popup_closed: u64,
    /// The rename field takes the focus when it first shows.
    rename_focus: bool,
    /// Edits sent this pass (Apply, or Yes to the question), kept until the style command takes
    /// them: a refusal puts them back.
    sent: Option<Sent>,
    /// A rename sent this pass, until the style command takes it.
    renamed: Option<Renamed>,
}

#[derive(Clone, Default)]
struct NumberBuffers {
    height: Option<String>,
    width: Option<String>,
    oblique: Option<String>,
}

/// A rename on its way to the style command: the action's place in the pass's list, and the names.
#[derive(Clone)]
struct Renamed {
    at: usize,
    from: String,
    to: String,
}

/// Edits on their way to the style command: the action's place in the pass's list, the style,
/// and the draft with the style it started from.
#[derive(Clone)]
struct Sent {
    at: usize,
    selected: String,
    edit: TextStyle,
    base: TextStyle,
}

/// The page the dialog shows.
#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    /// The styles and the chosen style's settings.
    #[default]
    Main,
    /// Asking whether to apply the edits before going on.
    Confirm,
    /// Naming a new style.
    New,
}

fn page(st: &State) -> Page {
    if st.confirm.is_some() {
        Page::Confirm
    } else if st.new_name.is_some() {
        Page::New
    } else {
        Page::Main
    }
}

/// The fallback dialog and the panel share one draft, but not their focus state.
fn switch_surface(st: &mut State, panel: bool) {
    if st.in_panel != panel {
        st.in_panel = panel;
        st.take_focus = false;
        st.focus_before = None;
        st.last_pass = None;
        st.layer = None;
        st.bounds = None;
        st.panel_root = None;
        st.has_keys = false;
        st.popup_was = false;
        st.last_focus = None;
        st.restore_to = None;
        st.popup_closed = 0;
        st.rename_focus = st.renaming.is_some();
    }
}

fn owns_widget(ctx: &egui::Context, st: &State, widget: &egui::Response) -> bool {
    if Some(widget.layer_id) != st.layer {
        return false;
    }
    if !st.in_panel {
        return true;
    }
    // Craft's measured controls can live under the dock's shared body.
    // Their hit rectangle is clipped to this tab. For scrolled-out controls
    // there is no hit rectangle, so follow the egui ancestry below.
    if widget.interact_rect.is_positive() && st.bounds.is_some_and(|bounds| bounds.contains(widget.interact_rect.center())) {
        return true;
    }
    let Some(root) = st.panel_root else { return false };
    let mut id = widget.id;
    // Follow the actual widget ancestry instead of its visible rectangle: a focused control
    // may have been scrolled outside the panel, and other docked panels share its layer.
    for _ in 0..64 {
        if id == root {
            return true;
        }
        let Some(rect) = ctx.widget_rect_last_pass(id) else { return false };
        if rect.parent_id == id {
            break;
        }
        id = rect.parent_id;
    }
    false
}

/// Follows who has the keys (see `State::has_keys`) from where the focus and the pointer are.
fn track_keys(ctx: &egui::Context, st: &mut State, popup_open: bool, pass: u64) {
    let focus = ctx.memory(|memory| memory.focused()).and_then(|id| ctx.read_response(id));
    match &focus {
        Some(widget) if owns_widget(ctx, st, widget) => st.has_keys = true,
        // A list or menu: opened from the dialog or from anywhere else, so nothing changes. One that
        // has just closed still shows its item as focused for a pass or two.
        Some(widget) if widget.layer_id.order == egui::Order::Foreground && (popup_open || pass <= st.popup_closed.saturating_add(2)) => {}
        // The drawing, the command line, another window, or an editor over the drawing.
        Some(_) => st.has_keys = false,
        None => {}
    }
    if let Some(at) = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None }) {
        // The topmost window under the pointer decides: the dialog gives it the keys, an item of a
        // list or menu changes nothing, anything else (another window, the drawing, a bar) takes
        // them away, even when a list is open and the click closes it.
        match ctx.layer_id_at(at) {
            Some(layer) if Some(layer) == st.layer && st.bounds.is_none_or(|rect| rect.contains(at)) => st.has_keys = true,
            Some(layer) if layer.order == egui::Order::Foreground && popup_open => {}
            _ => {
                st.has_keys = false;
                // The old stop can survive the click for one more pass on a
                // window title, where no other control takes the keyboard.
                if focus.as_ref().is_some_and(|w| owns_widget(ctx, st, w)) {
                    ctx.memory_mut(|memory| {
                        if let Some(id) = memory.focused() {
                            memory.surrender_focus(id);
                        }
                    });
                }
            }
        }
    }
}

/// The style command's parameters for `st` as `name`, not made current.
fn apply_params(name: &str, st: &TextStyle) -> Value {
    json!({
        "name": name,
        "font": st.font,
        "bigFont": st.big_font,
        "height": st.height,
        "widthFactor": st.width_factor,
        "oblique": st.oblique.to_degrees(),
        "backwards": st.backwards,
        "upsideDown": st.upside_down,
        "vertical": st.vertical,
        "annotative": st.annotative,
        "current": false,
    })
}

/// The style command's parameters for the fields `edit` changed from `base` only, so Apply
/// leaves alone what another route changed in the style since the edit began.
fn changed_params(name: &str, base: &TextStyle, edit: &TextStyle) -> Value {
    let (all, was) = (apply_params(name, edit), apply_params(name, base));
    let Value::Object(mut all) = all else { return Value::Null };
    all.retain(|key, value| matches!(key.as_str(), "name" | "current") || was.get(key) != Some(value));
    Value::Object(all)
}

/// `into` with the fields `from` changed from `unless`: a draft over the style as it is now, so a
/// field the draft did not touch shows a change made to it by another route.
fn over(into: &TextStyle, from: &TextStyle, unless: &TextStyle) -> TextStyle {
    let mut out = into.clone();
    macro_rules! take {
        ($($field:ident),*) => {$(
            if from.$field != unless.$field {
                out.$field = from.$field.clone();
            }
        )*};
    }
    take!(font, big_font, height, width_factor, oblique, backwards, upside_down, vertical, annotative);
    out
}

/// A draft's fields left as they were when the edit began follow the style as it is now, and
/// their baseline with them: each field is measured from the value it had when it was first
/// edited, so a change made by another route before then is not taken for no edit.
fn follow_untouched(saved: &TextStyle, edit: &mut TextStyle, base: &mut TextStyle) {
    macro_rules! follow {
        ($($field:ident),*) => {$(
            if edit.$field == base.$field {
                edit.$field = saved.$field.clone();
                base.$field = saved.$field.clone();
            }
        )*};
    }
    follow!(font, big_font, height, width_factor, oblique, backwards, upside_down, vertical, annotative);
}

/// Sends the draft `e` of the chosen style (`saved`) to the style command, remembering it in
/// case the command refuses it.
fn send(st: &mut State, saved: &TextStyle, e: TextStyle, actions: &mut Vec<(&'static str, Value)>) {
    actions.push(("style", changed_params(&saved.name, &st.base, &e)));
    st.sent = Some(Sent { at: actions.len() - 1, selected: st.selected.clone(), edit: e, base: st.base.clone() });
}

/// The style command took a rename: the selection and the edits waiting for Apply belong to the
/// style under its new name.
fn follow_rename(ctx: &egui::Context, state: &str, r: &Renamed) {
    let mut st: State = super::temp(ctx, state).unwrap_or_default();
    if st.selected == r.from {
        if let Some(e) = &mut st.edit {
            e.name.clone_from(&r.to);
            st.base.name.clone_from(&r.to);
        }
        st.selected.clone_from(&r.to);
    }
    super::set_temp(ctx, state, st);
}

/// The style command refused the edits sent: they wait again on their style, the dialog stays
/// open (a Close that asked first included), and it says why.
fn keep_draft(ctx: &egui::Context, state: &str, sent: Sent, why: &str, open: &mut bool) {
    let mut st: State = super::temp(ctx, state).unwrap_or_default();
    st.selected = sent.selected;
    st.edit = Some(sent.edit);
    st.base = sent.base;
    st.confirm = None;
    st.new_name = None;
    st.bad_input = Some(crate::tf!("The changes were not applied: {reason}", reason = why));
    *open = true;
    super::set_temp(ctx, state, st);
}

/// "style1", "style2", … : the first name not taken, as AutoCAD offers.
fn new_name(d: &Drawing) -> String {
    (1..10_000).map(|i| format!("style{i}")).find(|n| d.text_style(n).is_none()).unwrap_or_else(|| "style".into())
}

/// A name no text style can have (as -STYLE refuses it), trimmed.
fn bad_name(name: &str) -> bool {
    name.is_empty() || name.len() > 255 || name.contains(['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`'])
}

/// Whether style `name` can be deleted: not Standard, the current style or a style in use.
fn deletable(name: &str, current: &str, used: &Used) -> bool {
    !name.eq_ignore_ascii_case("Standard") && !name.eq_ignore_ascii_case(current) && !is_used(used, name)
}

/// The text styles in use, by ASCII lower-case name, as the engine matches style names.
type Used = HashSet<String>;

fn is_used(used: &Used, name: &str) -> bool {
    used.contains(&name.to_ascii_lowercase())
}

/// The text styles in use, worked out again only when the drawing changes.
fn in_use(ctx: &egui::Context, app: &CadApp) -> Arc<Used> {
    let Ok(st) = app.session.state() else { return Arc::default() };
    let key = (st.uid, st.revision);
    let id = egui::Id::unique("textstyle_in_use");
    if let Some((k, v)) = ctx.data(|m| m.get_temp::<((u64, u64), Arc<Used>)>(id))
        && k == key
    {
        return v;
    }
    let v: Arc<Used> = Arc::new(cadcraft_engine::cmd::text_styles_in_use(&st.doc).iter().map(|n| n.to_ascii_lowercase()).collect());
    ctx.data_mut(|m| m.insert_temp(id, (key, v.clone())));
    v
}

/// The installed fonts, listed again only when the font set changes (a font folder added or
/// removed, a rescan).
pub(crate) fn fonts(ctx: &egui::Context) -> Arc<Vec<FontEntry>> {
    let id = egui::Id::unique("textstyle_fonts");
    let generation = cadcraft_fonts::ttf::generation();
    if let Some((g, v)) = ctx.data(|m| m.get_temp::<(u64, Arc<Vec<FontEntry>>)>(id))
        && g == generation
    {
        return v;
    }
    let v = Arc::new(cadcraft_fonts::ttf::installed_fonts());
    ctx.data_mut(|m| m.insert_temp(id, (generation, v.clone())));
    v
}

/// SHX names are separate from the installed outline families and have no variants.
fn shx_fonts(ctx: &egui::Context) -> Arc<Vec<String>> {
    let id = egui::Id::unique("textstyle_shx_fonts");
    let generation = cadcraft_fonts::shx::generation();
    if let Some((g, v)) = ctx.data(|m| m.get_temp::<(u64, Arc<Vec<String>>)>(id))
        && g == generation
    {
        return v;
    }
    let v: Arc<Vec<String>> = Arc::new(cadcraft_fonts::shx::installed().into_iter().map(|stem| format!("{stem}.shx")).collect());
    ctx.data_mut(|m| m.insert_temp(id, (generation, v.clone())));
    v
}

/// Cached Select entries for the Text Style font picker (built-in stroke font, installed SHX fonts,
/// and deduplicated outline families), rebuilt only when the installed fonts change.
fn font_name_entries(ctx: &egui::Context, fonts: &[FontEntry], shx: &[String]) -> Arc<Vec<Entry<String>>> {
    let id = egui::Id::unique("textstyle_font_entries");
    let key = (cadcraft_fonts::ttf::generation(), cadcraft_fonts::shx::generation());
    if let Some((g, entries)) = ctx.data(|m| m.get_temp::<((u64, u64), Arc<Vec<Entry<String>>>)>(id))
        && g == key
    {
        return entries;
    }
    let mut families: Vec<&str> = Vec::new();
    for e in fonts {
        if families.last() != Some(&e.family.as_str()) {
            families.push(&e.family);
        }
    }
    let entries: Arc<Vec<Entry<String>>> = Arc::new(
        std::iter::once(BUILTIN_FONT)
            .chain(shx.iter().map(String::as_str))
            .chain(families)
            .map(|family| Entry::new(family.to_owned(), family.to_owned()))
            .collect(),
    );
    ctx.data_mut(|m| m.insert_temp(id, (key, entries.clone())));
    entries
}

fn is_builtin(font: &str) -> bool {
    font.trim().is_empty() || font.trim().eq_ignore_ascii_case(BUILTIN_FONT)
}

/// The installed face a style's font names: by file name ("arialbd.ttf", "arialbd"), else by
/// family (its Regular face, or its first).
fn face_of<'a>(font: &str, fonts: &'a [FontEntry]) -> Option<&'a FontEntry> {
    let f = font.trim().to_ascii_lowercase();
    // The catalog resolves bare outline names. Explicit SHX names must not match by stem.
    if f.is_empty() || f.ends_with(".shx") {
        return None;
    }
    // Any case: font files are often named in capitals (ARIALN.TTF), and the renderer finds them so.
    // Only a known outline extension is a file's: "Acme.Display" keeps its dot, as the renderer reads it
    let stem = |s: &str| {
        let s = s.to_ascii_lowercase();
        [".ttf", ".otf", ".ttc", ".otc"].iter().find_map(|ext| s.strip_suffix(ext).map(str::to_string)).unwrap_or(s)
    };
    fonts
        .iter()
        .find(|e| e.file.eq_ignore_ascii_case(&f) || stem(&e.file) == stem(&f))
        .or_else(|| fonts.iter().filter(|e| e.family.eq_ignore_ascii_case(&f)).min_by_key(|e| !e.style.eq_ignore_ascii_case("Regular")))
}

fn restore_popup_focus(ctx: &egui::Context, st: &mut State, pass: u64) {
    // The focus a closed list or menu owes back: only to a control that is still there and
    // enabled (the choice may have turned a button off, hidden a row or deleted a style); else the
    // chosen style takes it. A focus request already waiting is not overridden.
    if let Some((id, since)) = st.restore_to
        && pass >= since.saturating_add(2)
    {
        st.restore_to = None;
        // Not when the person has moved the focus to another control of the dialog meanwhile.
        let moved = ctx
            .memory(|memory| memory.focused())
            .is_some_and(|now| now != id && ctx.read_response(now).is_some_and(|widget| owns_widget(ctx, st, &widget)));
        if st.has_keys && !moved {
            if !st.take_focus && ctx.read_response(id).is_some_and(|widget| widget.enabled() && owns_widget(ctx, st, &widget)) {
                focus::request(ctx, FocusTarget::Id(id));
            } else {
                st.take_focus = true;
            }
        }
    }
}

fn remember_popup_focus(ctx: &egui::Context, st: &mut State, popup_open: bool, pass: u64) {
    // A list or menu of the dialog that a key closed (Escape, or Enter or Space on an item) gives
    // the focus back to the control that opened it, while the dialog has the keys. egui drops the
    // focus as an Escape arrives and takes a chosen item's focus with the list, so nothing else
    // would hold it.
    let by_key = !craft::ui::runtime::keys::escape_places(ctx).is_empty()
        || crate::framework::escape_pressed(ctx)
        || ctx.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
    let popup_now = egui::Popup::is_any_open(ctx) || !overlay::open_popups(ctx).is_empty();
    if popup_open
        && !popup_now
        && by_key
        && st.has_keys
        && let Some(id) = st.last_focus
    {
        // Given back two passes later, once what the menu or list did has been drawn.
        st.restore_to = Some((id, pass));
    }
    // Only a list or menu that a key closed: its last item then still looks focused for a pass or
    // two. One that a click closed gives the focus to whatever was clicked, an editor over the
    // drawing included.
    if popup_open && !popup_now && by_key {
        st.popup_closed = pass;
    }
    // A searchable list can keep its search field through the closing frames.
    // When the field disappears, return to the opener only if focus is vacant
    // and the dialog still owns the keyboard.
    if popup_open
        && !popup_now
        && st.has_keys
        && ctx.memory(|m| m.focused().is_none())
        && let Some(id) = st.last_focus
        && ctx.read_response(id).is_none_or(|widget| widget.enabled())
    {
        focus::request(ctx, FocusTarget::Id(id));
    }
    st.popup_was = popup_now;
    if let Some(id) = ctx.memory(|memory| memory.focused()).filter(|id| ctx.read_response(*id).is_some_and(|widget| owns_widget(ctx, st, &widget))) {
        st.last_focus = Some(id);
    }
}

fn reset_for_drawing(st: &mut State, uid: u64) {
    if st.doc_uid != uid {
        // A drawing switch starts the page state again. What the dialog remembers about the focus
        // belongs to the dialog, not to the drawing, and a field of the old drawing that held the
        // focus is gone: the styles take it when the dialog has the keys.
        *st = State {
            doc_uid: uid,
            focus_before: st.focus_before,
            last_pass: st.last_pass,
            layer: st.layer,
            bounds: st.bounds,
            panel_root: st.panel_root,
            in_panel: st.in_panel,
            has_keys: st.has_keys,
            popup_was: st.popup_was,
            last_focus: st.last_focus,
            take_focus: st.has_keys,
            ..State::default()
        };
    }
}

/// Drops the draft and field buffers once another drawing is active, whether or not the editor is
/// drawn: a draft kept while the panel is hidden must not come back after a visit to another
/// drawing. Run on every logic pass.
pub(crate) fn forget_draft_of_other_drawing(app: &CadApp, ctx: &egui::Context) {
    let Ok(doc_state) = app.session.state() else { return };
    let Some(mut st) = super::temp::<State>(ctx, STATE) else { return };
    if st.doc_uid != doc_state.uid {
        reset_for_drawing(&mut st, doc_state.uid);
        super::set_temp(ctx, STATE, st);
    }
}

// A Craft name field consumes Escape before the enclosing page sees it.
fn editor_escape(ctx: &egui::Context, st: &State) -> bool {
    crate::framework::escape_pressed(ctx)
        || ((st.new_name.is_some() || st.renaming.is_some()) && !craft::ui::runtime::keys::escape_places(ctx).is_empty())
}

/// Escape dismisses only the innermost editor page, preserving pending style edits.
fn cancel_inner_page(st: &mut State) -> bool {
    if st.confirm.take().is_some() || st.new_name.take().is_some() || st.renaming.take().is_some() {
        st.take_focus = true;
        true
    } else {
        false
    }
}

pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> super::Action {
    let used = in_use(ctx, app);
    let fonts = fonts(ctx);
    let Ok(doc_state) = app.session.state() else {
        super::no_drawing(ctx, crate::tl!("Text Style"), open);
        return None;
    };
    let d = &*doc_state.doc;
    let mut st: State = super::temp(ctx, STATE).unwrap_or_default();
    switch_surface(&mut st, false);
    // The first pass of an opening: the dialog takes the focus, and remembers what had it, so
    // closing gives it back. It is drawn on every pass while it is open, so a gap means it was
    // closed (by any route, or replaced by another dialog) and has opened again.
    let pass = ctx.cumulative_pass_nr();
    let opening = st.last_pass.is_none_or(|last| last.saturating_add(1) < pass);
    st.last_pass = Some(pass);
    // Read before the dialog draws: a popup closes itself on an Escape while it is drawn.
    let popup_open = st.popup_was || egui::Popup::is_any_open(ctx) || !overlay::open_popups(ctx).is_empty();
    track_keys(ctx, &mut st, popup_open, pass);
    if opening {
        st.focus_before = ctx.memory(|memory| memory.focused());
        st.has_keys = true;
        st.bad_input = None;
    }
    restore_popup_focus(ctx, &mut st, pass);
    reset_for_drawing(&mut st, doc_state.uid);
    let current = d.header.str("TEXTSTYLE", "Standard");
    if d.text_style(&st.selected).is_none() {
        st.selected = current.clone();
        st.edit = None;
        st.numbers = NumberBuffers::default();
    }
    let saved = d.text_style(&st.selected).cloned().unwrap_or_default();
    let mut actions: Vec<(&'static str, Value)> = Vec::new();
    // Asked to close from outside (⌘W): as its ×, which asks first when edits wait.
    let mut keep = std::mem::replace(open, true);
    let page_before = page(&st);
    let dialog = Dialog::new(crate::tl!("Text Style")).opened(Bind::bound(&mut keep));
    // The name and confirmation prompts should fit their contents, even after resizing the editor.
    let (id, dialog) = match page_before {
        Page::Main => (egui::Id::unique(STATE), dialog.resizable(true).overlay(|layer| layer.size(vec2(720.0, 412.0)))),
        Page::New => (egui::Id::unique((STATE, "new")), dialog.resizable(true).overlay(|layer| layer.size(vec2(354.0, 154.0)))),
        Page::Confirm => (egui::Id::unique((STATE, "confirm")), dialog.resizable(true).overlay(|layer| layer.size(vec2(410.0, 162.0)))),
    };
    crate::dialogs::tool(ctx, id, dialog, |ui| {
        st.layer = Some(ui.layer_id());
        if let Some(after) = st.confirm.clone() {
            confirm_page(ui, d, &mut st, &saved, after, &mut actions, open);
        } else if st.new_name.is_some() {
            new_page(ui, d, &mut st, &saved, &mut actions);
        } else {
            main_page(ui, d, &mut st, &saved, &current, &used, &fonts, &mut actions, open, false);
        }
    });
    if !keep {
        request(d, &mut st, After::Close, &mut actions, open);
    }
    // Escape cancels the innermost thing first: a question (keeping the edits), the New page or a
    // rename. Only the plain styles page closes on it, asking first when edits wait. A popup with
    // the keys (the font list) takes the Escape itself, so it closes the list, not the dialog; and
    // an Escape meant for something else (a command running in the drawing) is left to it.
    if *open && keep && st.has_keys && !popup_open && editor_escape(ctx, &st) && !cancel_inner_page(&mut st) {
        request(d, &mut st, After::Close, &mut actions, open);
    }
    // A page that has just appeared takes the focus: the question, the name field, or the styles.
    if opening || page(&st) != page_before || actions.iter().any(|(command, _)| *command == "style.delete") {
        st.take_focus = true;
    }
    if !*open {
        // The focus goes back only when the dialog had the keys and the control is still there (a
        // menu item that opened the dialog is gone): not taken from what the person moved to since.
        let there = |id: &egui::Id| ctx.read_response(*id).is_some();
        if let Some(id) = st.focus_before.take().filter(|id| st.has_keys && there(id)) {
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
    }
    remember_popup_focus(ctx, &mut st, popup_open, pass);
    finish(app, ctx, STATE, st, actions, open);
    None
}

/// The same editor in a native dock. Its draft survives hiding the tab and opening the
/// fallback dialog; a drawing switch resets it, just as in STYLE.
pub(crate) fn panel(app: &mut CadApp, ui: &mut egui::Ui, raised: bool) {
    if app.ui.dialog.as_deref() == Some("textstyle") {
        UiText::new(crate::tl!("Editing text styles in the dialog.")).show(ui);
        return;
    }
    let ctx = ui.ctx().clone();
    let used = in_use(&ctx, app);
    let fonts = fonts(&ctx);
    let Ok(doc_state) = app.session.state() else {
        UiText::new(crate::tl!("No drawing open.")).show(ui);
        return;
    };
    let d = &*doc_state.doc;
    let mut st: State = super::temp(&ctx, STATE).unwrap_or_default();
    switch_surface(&mut st, true);
    let pass = ctx.cumulative_pass_nr();
    // A hidden or replaced tab cannot own a popup or recover its old focus.
    if st.last_pass.is_none_or(|last| last.saturating_add(1) < pass) {
        st.has_keys = false;
        st.last_focus = None;
        st.restore_to = None;
        st.popup_was = false;
    }
    st.last_pass = Some(pass);
    st.layer = Some(ui.layer_id());
    st.bounds = Some(ui.max_rect().intersect(ui.clip_rect()));
    let popup_open = st.popup_was || egui::Popup::is_any_open(&ctx) || !overlay::open_popups(&ctx).is_empty();
    track_keys(&ctx, &mut st, popup_open, pass);
    st.panel_root = Some(ui.unique_id());
    reset_for_drawing(&mut st, doc_state.uid);
    if raised {
        st.has_keys = true;
        st.take_focus = true;
    }
    restore_popup_focus(&ctx, &mut st, pass);
    let current = d.header.str("TEXTSTYLE", "Standard");
    if d.text_style(&st.selected).is_none() {
        st.selected = current.clone();
        st.edit = None;
        st.numbers = NumberBuffers::default();
    }
    let saved = d.text_style(&st.selected).cloned().unwrap_or_default();
    let mut actions = Vec::new();
    let mut open = true;
    let page_before = page(&st);
    egui::ScrollArea::both().id_salt("textstyle_panel_scroll").auto_shrink([false, false]).show(ui, |ui| {
        if let Some(after) = st.confirm.clone() {
            confirm_page(ui, d, &mut st, &saved, after, &mut actions, &mut open);
        } else if st.new_name.is_some() {
            new_page(ui, d, &mut st, &saved, &mut actions);
        } else {
            main_page(ui, d, &mut st, &saved, &current, &used, &fonts, &mut actions, &mut open, true);
        }
    });
    if open && st.has_keys && !popup_open && editor_escape(&ctx, &st) {
        cancel_inner_page(&mut st);
    }
    if page(&st) != page_before || actions.iter().any(|(command, _)| *command == "style.delete") {
        st.take_focus = true;
    }
    remember_popup_focus(&ctx, &mut st, popup_open, pass);
    finish(app, &ctx, STATE, st, actions, &mut open);
    if !open {
        let _ = crate::docking::command(app, false, &json!({"operation":"close", "panel":"textStyles"}));
    }
}

fn finish(app: &mut CadApp, ctx: &egui::Context, state: &str, mut st: State, actions: Vec<(&'static str, Value)>, open: &mut bool) {
    let sent = st.sent.take();
    let renamed = st.renamed.take();
    super::set_temp(ctx, state, st);
    // Errors are echoed on the command line by `run`; a failed step stops the rest, and edits it
    // refused are kept.
    for (i, (cmd, p)) in actions.into_iter().enumerate() {
        let rename = renamed.as_ref().filter(|r| r.at == i);
        match app.run(cmd, p) {
            Ok(_) => {
                if let Some(r) = rename {
                    follow_rename(ctx, state, r);
                }
            }
            Err(e) => {
                if let Some(sent) = sent.filter(|sent| sent.at == i) {
                    keep_draft(ctx, state, sent, &e.to_string(), open);
                }
                if rename.is_some() {
                    let mut st: State = super::temp(ctx, state).unwrap_or_default();
                    st.bad_input = Some(crate::tf!("The style was not renamed: {reason}", reason = e.to_string()));
                    super::set_temp(ctx, state, st);
                }
                break;
            }
        }
    }
}

/// Do `after` now, or ask first when the chosen style has edits not applied.
fn request(d: &Drawing, st: &mut State, after: After, actions: &mut Vec<(&'static str, Value)>, open: &mut bool) {
    if st.edit.is_some() {
        st.confirm = Some(after);
    } else {
        perform(d, st, after, actions, open);
    }
}

fn perform(d: &Drawing, st: &mut State, after: After, actions: &mut Vec<(&'static str, Value)>, open: &mut bool) {
    match after {
        After::Select(name) => {
            st.selected = name;
            st.edit = None;
            st.numbers = NumberBuffers::default();
            st.bad_input = None;
            st.big_font_on = false;
        }
        After::SetCurrent(name) => {
            actions.push(("style.current", json!({ "name": name })));
            // The button disables itself: the focus goes to the styles, not nowhere.
            st.take_focus = true;
        }
        After::New => st.new_name = Some(new_name(d)),
        After::Close => {
            // The page state outlives the window: the next STYLE opens on the styles, not on New
            // or a rename left open.
            st.new_name = None;
            st.renaming = None;
            // Nor on a refusal from before: the fields show the saved values again.
            st.bad_input = None;
            st.numbers = NumberBuffers::default();
            *open = false;
        }
    }
}

fn confirm_page(
    ui: &mut egui::Ui,
    d: &Drawing,
    st: &mut State,
    saved: &TextStyle,
    after: After,
    actions: &mut Vec<(&'static str, Value)>,
    open: &mut bool,
) {
    UiText::new(crate::tf!("The style {style} has been modified. Do you want to save your changes?", style = saved.name)).show(ui);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let yes = Button::new(crate::tl!("Yes")).show(ui).response;
        if st.take_focus {
            yes.request_focus();
            st.take_focus = false;
        }
        if yes.clicked() {
            if let Some(e) = st.edit.take() {
                send(st, saved, e, actions);
            }
            st.bad_input = None;
            st.confirm = None;
            perform(d, st, after.clone(), actions, open);
        }
        if Button::new(crate::tl!("No")).show(ui).clicked() {
            st.edit = None;
            st.numbers = NumberBuffers::default();
            st.confirm = None;
            perform(d, st, after.clone(), actions, open);
        }
        if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
            st.confirm = None;
        }
    });
}

fn new_page(ui: &mut egui::Ui, d: &Drawing, st: &mut State, saved: &TextStyle, actions: &mut Vec<(&'static str, Value)>) {
    let mut name = st.new_name.clone().unwrap_or_default();
    UiText::new(crate::tl!("New Text Style")).role(TypeRole::BodyStrong).show(ui);
    let mut enter = false;
    ui.horizontal(|ui| {
        let caption = UiText::new(crate::tl!("Style Name")).show(ui);
        let mut field = TextField::new(crate::tl!("Style Name"), Bind::bound(&mut name)).limit(None).width_chars(25).submits();
        if std::mem::take(&mut st.take_focus) {
            field = field.request_focus(FocusRequest::Take);
        }
        let r = field.show(ui);
        r.response.labelled_by(caption.id);
        enter = r.submitted;
    });
    let trimmed = name.trim().to_string();
    let taken = d.text_style(&trimmed).is_some();
    let bad = bad_name(&trimmed);
    if taken {
        UiText::new(crate::tl!("A text style with this name already exists.")).shade(Shade::Muted).show(ui);
    }
    ui.add_space(8.0);
    Row::new().show(ui, |ui, _| {
        if (Button::new(crate::tl!("OK")).enabled(!taken && !bad).show(ui).clicked() || enter && !taken && !bad) && st.new_name.is_some() {
            // The new style starts with the chosen style's settings.
            actions.push(("style", apply_params(&trimmed, saved)));
            st.selected = trimmed.clone();
            st.edit = None;
            st.numbers = NumberBuffers::default();
            st.new_name = None;
        }
        if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
            st.new_name = None;
        }
    });
    if st.new_name.is_some() {
        st.new_name = Some(name);
    }
}

#[allow(clippy::too_many_arguments)]
fn main_page(
    ui: &mut egui::Ui,
    d: &Drawing,
    st: &mut State,
    saved: &TextStyle,
    current: &str,
    used: &Used,
    fonts: &[FontEntry],
    actions: &mut Vec<(&'static str, Value)>,
    open: &mut bool,
    compact: bool,
) {
    UiText::new(crate::tf!("Current text style: {style}", style = current)).shade(Shade::Muted).show(ui);
    ui.add_space(4.0);
    // The draft's changes over the style as it is now: a field it did not touch shows its current value.
    if let Some(e) = &mut st.edit {
        follow_untouched(saved, e, &mut st.base);
    }
    let shown = st.edit.as_ref().map_or_else(|| saved.clone(), |e| over(saved, e, &st.base));
    let mut v = shown.clone();
    let before = st.selected.clone();
    let mut deleted = false;
    let mut pending = None;
    let sections = |ui: &mut egui::Ui| {
        // The styles and the preview.
        ui.vertical(|ui| {
            ui.set_width(200.0);
            let styles = UiText::new(crate::tl!("Styles")).role(TypeRole::BodyStrong).show(ui);
            let focus_target = style_list(ui, d, st, current, used, actions, &mut pending);
            let filters = [Entry::new(false, crate::tl!("All styles")), Entry::new(true, crate::tl!("Styles in use"))];
            let pick = Select::new(crate::tl!("Styles"), Bind::given(st.in_use_only), &filters).no_wheel_when_focused().show(ui);
            if let Some(&in_use_only) = pick.events.committed()
                && in_use_only != st.in_use_only
            {
                st.in_use_only = in_use_only;
            }
            let filter = pick.response.labelled_by(styles.id);
            // The dialog opens on the chosen style, so a keyboard user starts there rather than in
            // the document behind it; the filter takes the focus when it hides every style.
            if st.take_focus {
                let target = focus_target.unwrap_or(filter);
                st.take_focus = !focus::request(ui.ctx(), FocusTarget::Id(target.id));
            }
            ui.add_space(6.0);
            UiText::new(crate::tl!("Preview")).role(TypeRole::BodyStrong).show(ui);
            preview(ui, d, &v, vec2(200.0, 70.0));
        });
        ui.add_space(12.0);
        // The font, size and effects.
        ui.vertical(|ui| {
            ui.set_width(330.0);
            font_group(ui, st, &mut v, fonts);
            ui.add_space(6.0);
            size_group(ui, d, &mut v, st);
            ui.add_space(6.0);
            effects_group(ui, &mut v, st);
            if let Some(why) = &st.bad_input {
                // The field went back to its value: say why. Focus stays in the field's row, so
                // a screen reader is told through a live region.
                let shown = UiText::new(why.as_str().to_string()).tone(Tone::Warn).show(ui);
                ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Polite));
            }
        });
        // The buttons.
        ui.vertical(|ui| {
            ui.set_width(110.0);
            if Button::new(crate::tl!("Set Current"))
                .enabled(!st.selected.eq_ignore_ascii_case(current))
                .sizing(craft::ui::contract::Sizing::FillWidth)
                .show(ui)
                .clicked()
            {
                pending = Some(After::SetCurrent(st.selected.clone()));
            }
            if Button::new(crate::tl!("New...")).sizing(craft::ui::contract::Sizing::FillWidth).show(ui).clicked() {
                pending = Some(After::New);
            }
            // The list's context menu has Rename for the pointer; this is the way by the keyboard.
            if Button::new(crate::tl!("Rename"))
                .enabled(!st.selected.eq_ignore_ascii_case("Standard"))
                .sizing(craft::ui::contract::Sizing::FillWidth)
                .show(ui)
                .clicked()
            {
                st.renaming = Some((st.selected.clone(), st.selected.clone()));
                st.rename_focus = true;
            }
            if Button::new(crate::tl!("Delete"))
                .enabled(deletable(&st.selected, current, used))
                .sizing(craft::ui::contract::Sizing::FillWidth)
                .show(ui)
                .clicked()
            {
                actions.push(("style.delete", json!({ "name": st.selected })));
                deleted = true;
            }
        });
    };
    if compact {
        ui.vertical(sections);
    } else {
        ui.horizontal_top(sections);
    }
    // An edit made this frame, or none when it is back to the saved style (kept as it was when
    // another style was chosen or a question is waiting).
    if deleted {
        st.edit = None;
        st.numbers = NumberBuffers::default();
        st.take_focus = true;
    } else if st.selected == before && st.confirm.is_none() && st.new_name.is_none() && v != shown {
        // What changed this pass goes over the draft, which is measured from the style as the
        // first edit found it, so that Apply sends what changed; a draft put back is no edit.
        let (base, edit) = st.edit.take().map_or_else(|| (saved.clone(), saved.clone()), |e| (st.base.clone(), e));
        let edit = over(&edit, &v, &shown);
        st.base = base;
        st.edit = (edit != st.base).then_some(edit);
    }
    if let Some(after) = pending {
        request(d, st, after, actions, open);
    }
    crate::dialogs::rule(ui);
    ui.horizontal(|ui| {
        if Button::new(crate::tl!("Apply")).enabled(st.edit.is_some()).show(ui).clicked()
            && let Some(e) = st.edit.take()
        {
            send(st, saved, e, actions);
            st.bad_input = None;
            // Apply disables itself: the focus goes to the styles, not nowhere.
            st.take_focus = true;
        }
        if Button::new(crate::tl!("Close Text Style")).painted(crate::tl!("Close")).show(ui).clicked() {
            request(d, st, After::Close, actions, open);
        }
    });
}

fn style_list(
    ui: &mut egui::Ui,
    d: &Drawing,
    st: &mut State,
    current: &str,
    used: &Used,
    actions: &mut Vec<(&'static str, Value)>,
    pending: &mut Option<After>,
) -> Option<egui::Response> {
    let mut chosen = None;
    let mut first = None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("textstyle_list").max_height(170.0).auto_shrink([false, true]).show(ui, |ui| {
            for s in &d.text_styles {
                let is_current = s.name.eq_ignore_ascii_case(current);
                if st.in_use_only && !is_current && !is_used(used, &s.name) {
                    continue;
                }
                ui.horizontal(|ui| {
                    // Annotative styles are marked, as AutoCAD marks them.
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                    if s.annotative {
                        icons::paint(ui.painter(), r, Icon::Annotative, false);
                    }
                    let row = crate::dialogs::choice(ui, &s.name, st.selected == s.name, is_current);
                    let resp = row.edit.response;
                    // The painted mark is also in the name, which starts with the visible style name.
                    let resp = if s.annotative { resp.accessible_name(crate::tf!("{style} (annotative)", style = s.name)) } else { resp };
                    // The bold current style is told apart from the other unselected rows by its description
                    if is_current {
                        ui.ctx().accesskit_node_builder(resp.id, |node| node.set_description(crate::tl!("Current text style")));
                    }
                    if st.selected == s.name {
                        chosen = Some(resp.clone());
                    }
                    first.get_or_insert_with(|| resp.clone());
                    if row.clicks > 0 && st.selected != s.name {
                        *pending = Some(After::Select(s.name.clone()));
                    }
                    crate::framework::context_menu(ui, s.name.clone(), &resp, s.name.as_str(), |ui| {
                        if MenuItem::new(crate::tl!("Set Current")).enabled(!is_current).show(ui).ran {
                            // As the button beside the list: edits not applied are asked about first.
                            *pending = Some(After::SetCurrent(s.name.clone()));
                        }
                        if MenuItem::new(crate::tl!("Rename")).enabled(!s.name.eq_ignore_ascii_case("Standard")).show(ui).ran {
                            st.renaming = Some((s.name.clone(), s.name.clone()));
                            st.rename_focus = true;
                        }
                        if MenuItem::new(crate::tl!("Delete")).enabled(deletable(&s.name, current, used)).show(ui).ran {
                            actions.push(("style.delete", json!({ "name": s.name })));
                        }
                    });
                });
            }
        });
    });
    if let Some((from, to)) = &mut st.renaming {
        let from = from.clone();
        let mut done = false;
        ui.horizontal(|ui| {
            let mut field = TextField::new(crate::tl!("Name"), Bind::bound(to)).limit(None).width_chars(13).submits();
            if std::mem::take(&mut st.rename_focus) {
                field = field.request_focus(FocusRequest::Take);
            }
            let r = field.show(ui);
            let name = to.trim().to_string();
            // Only a name the rename takes: a refused one would leave the selection on no style
            // (and drop the edits waiting for Apply).
            let usable = !bad_name(&name) && d.text_style(&name).is_none_or(|t| t.name.eq_ignore_ascii_case(&from));
            let enter = r.submitted;
            if Button::new(crate::tl!("OK")).enabled(usable).show(ui).clicked() || enter && usable {
                if name != from {
                    // The selection and the edits waiting for Apply follow the new name only once
                    // the rename is taken (`follow_rename`); a refused one leaves them as they are
                    actions.push(("style.rename", json!({ "from": from, "to": name })));
                    st.renamed = Some(Renamed { at: actions.len() - 1, from: from.clone(), to: name });
                }
                done = true;
            }
        });
        if done {
            st.renaming = None;
            st.take_focus = true;
        }
    }
    // Where the dialog puts the focus: the chosen style, or the first one shown when the filter
    // hides the chosen one.
    chosen.or(first)
}

fn heading(ui: &mut egui::Ui, text: &str) {
    UiText::new(text.to_string()).role(TypeRole::BodyStrong).show(ui);
}

fn font_group(ui: &mut egui::Ui, st: &mut State, v: &mut TextStyle, fonts: &[FontEntry]) {
    heading(ui, crate::tl!("Font"));
    let face = face_of(&v.font, fonts).cloned();
    Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("textstyle_font").show(ui, |ui, _| {
        let font_label = UiText::new(crate::tl!("Font Name")).show(ui);
        let shown = match &face {
            Some(f) => f.family.clone(),
            None if is_builtin(&v.font) => BUILTIN_FONT.to_string(),
            // An SHX font (or another the renderer finds outside the catalog) is drawn as named.
            None if cadcraft_fonts::ttf::available(&v.font) => v.font.clone(),
            None => crate::tf!("{font} (not installed)", font = v.font),
        };
        let shx = shx_fonts(ui.ctx());
        let names = font_name_entries(ui.ctx(), fonts, &shx);
        // A modeless tool can lose focus to another window while a list
        // remains open. Its search field must leave that transfer intact.
        let font_id = ui.scope_id().with("font_name");
        let ctx = ui.ctx().clone();
        // The dock and other panels share a layer, so remember the actual
        // opener before the search field takes keyboard focus.
        if st.in_panel && !craft::ui::runtime::measure::active(&ctx) && focus::is_focused(&ctx, font_id) {
            st.has_keys = true;
            st.last_focus = Some(font_id);
        }
        let mut other = None;
        if !st.has_keys
            && let Some(opener) = ctx.read_response(font_id)
            && let Some((popup, anchor, _)) = overlay::open_popups(&ctx).last()
            && anchor.contains(opener.rect.center())
        {
            other = ctx.memory(|m| m.focused());
            if crate::framework::escape_pressed(&ctx) || !craft::ui::runtime::keys::escape_places(&ctx).is_empty() {
                overlay::request_close(&ctx, *popup, CloseReason::Escape);
            }
        }
        let font_name = Select::new(crate::tl!("Font Name"), Bind::given(shown.clone()), &names)
            .id(font_id)
            .searchable()
            .search_label(crate::tl!("Search fonts"))
            .unlisted_label(shown)
            .no_wheel_when_focused()
            .show(ui);
        // A closed search popup can leave the dock without a focused child.
        if st.in_panel
            && !craft::ui::runtime::measure::active(&ctx)
            && st.has_keys
            && st.popup_was
            && overlay::open_popups(&ctx).is_empty()
            && st.last_focus == Some(font_id)
            && ctx.memory(|m| m.focused().is_none())
        {
            focus::request(&ctx, FocusTarget::Id(font_id));
        }
        if let Some(id) = other {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if let Some(family) = font_name.events.committed() {
            if family == BUILTIN_FONT || shx.contains(family) {
                v.font.clone_from(family);
            } else {
                // Keep the style when the new family has it, then prefer Regular.
                let want = face.as_ref().map_or("Regular", |f| f.style.as_str());
                let in_family = || fonts.iter().filter(|e| e.family == *family);
                let pick = in_family()
                    .find(|e| e.style.eq_ignore_ascii_case(want))
                    .or_else(|| in_family().find(|e| e.style.eq_ignore_ascii_case("Regular")))
                    .or_else(|| in_family().next());
                if let Some(p) = pick {
                    v.font = p.file.clone();
                }
            }
        }
        font_name.response.labelled_by(font_label.id);

        let style_label = UiText::new(crate::tl!("Font Style")).show(ui);
        let styles = fonts
            .iter()
            .filter(|e| face.as_ref().is_some_and(|f| f.family == e.family))
            .map(|e| Entry::new(e.file.clone(), e.style.clone()))
            .collect::<Vec<_>>();
        let style = Select::new(crate::tl!("Font Style"), Bind::given(face.as_ref().map(|f| f.file.clone()).unwrap_or_default()), &styles)
            .enabled(face.is_some())
            .unlisted_label(crate::tl!("Regular"))
            .no_wheel_when_focused()
            .show(ui);
        style.response.labelled_by(style_label.id);
        if let Some(file) = style.events.committed() {
            v.font = file.clone();
        }
    });
    // A big font extends an SHX font with Asian characters.
    let shx = face.is_none() && cadcraft_fonts::is_shx_name(&v.font);
    let mut use_big = shx && (!v.big_font.is_empty() || st.big_font_on);
    if Checkbox::new(Bind::bound(&mut use_big)).label(crate::tl!("Use Big Font")).enabled(shx).show(ui).response.changed() {
        st.big_font_on = use_big;
        if !use_big {
            v.big_font.clear();
        }
    }
    if use_big {
        Row::new().show(ui, |ui, _| {
            let caption = UiText::new(crate::tl!("Big Font")).show(ui);
            TextField::new(crate::tl!("Big Font"), Bind::bound(&mut v.big_font))
                .limit(None)
                .width_chars(18)
                .show(ui)
                .response
                .labelled_by(caption.id);
        });
    }
}

/// A number field that commits what the user entered when `accept` takes it. An entry it refuses
/// leaves the value as it was and sets `note` to `refused`, which the dialog shows; an accepted
/// one clears the note.
fn checked_field<T>(
    ui: &mut egui::Ui,
    id: egui::Id,
    shown: &str,
    label: egui::Id,
    buffer: &mut Option<String>,
    note: &mut Option<String>,
    validate: impl FnOnce(&str) -> Result<T, String>,
) -> Option<T> {
    // An emptied field is an entry too: refused with the reason, not silently put back.
    let entered = retained_expr_commit(ui, id, shown, Some(label), buffer)?;
    match validate(&entered) {
        Ok(value) => {
            *note = None;
            Some(value)
        }
        Err(why) => {
            *note = Some(why);
            None
        }
    }
}

fn size_group(ui: &mut egui::Ui, d: &Drawing, v: &mut TextStyle, st: &mut State) {
    heading(ui, crate::tl!("Size"));
    Checkbox::new(Bind::bound(&mut v.annotative)).label(crate::tl!("Annotative")).show(ui);
    Checkbox::new(Bind::bound(&mut false))
        .label(crate::tl!("Match text orientation to layout"))
        .enabled(false)
        .tooltip(TooltipSpec::new("").disabled_text(crate::tl!("Not available yet: CADCraft doesn't keep this setting.")))
        .show(ui);
    let (lu, lp) = (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4));
    ui.horizontal(|ui| {
        let label = UiText::new((if v.annotative { crate::tl!("Paper Text Height") } else { crate::tl!("Height") }).to_string()).show(ui);
        let shown = cadcraft_engine::units::format_distance(v.height, lu, lp);
        let id = egui::Id::unique(("textstyle_height", st.doc_uid, &v.name));
        let validate = |t: &str| {
            cadcraft_engine::units::parse_distance(t)
                .filter(|h| h.is_finite() && *h >= 0.0)
                .ok_or_else(|| crate::tl!("The height must be a number, 0 or more.").to_string())
        };
        if let Some(h) = checked_field(ui, id, &shown, label.id, &mut st.numbers.height, &mut st.bad_input, validate) {
            v.height = h;
        }
    })
    .response
    .on_hover_text(crate::tl!("0 asks for the height each time text is placed; a fixed height is used for all text in the style."));
}

/// A number as a field shows it: up to four decimals, without trailing zeros.
fn trimmed(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

fn effects_group(ui: &mut egui::Ui, v: &mut TextStyle, st: &mut State) {
    heading(ui, crate::tl!("Effects"));
    Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("textstyle_effects").show(ui, |ui, _| {
        Checkbox::new(Bind::bound(&mut v.upside_down)).label(crate::tl!("Upside down")).show(ui);
        Row::new().show(ui, |ui, _| {
            let label = UiText::new(crate::tl!("Width Factor")).show(ui);
            let id = egui::Id::unique(("textstyle_width", st.doc_uid, &v.name));
            let validate = |t: &str| {
                t.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|w| w.is_finite() && *w > 0.0 && *w <= 100.0)
                    .ok_or_else(|| crate::tl!("The width factor must be above 0 and at most 100.").to_string())
            };
            if let Some(w) = checked_field(ui, id, &trimmed(v.width_factor), label.id, &mut st.numbers.width, &mut st.bad_input, validate) {
                v.width_factor = w;
            }
        });

        Checkbox::new(Bind::bound(&mut v.backwards)).label(crate::tl!("Backwards")).show(ui);
        Row::new().show(ui, |ui, _| {
            let label = UiText::new(crate::tl!("Oblique Angle")).show(ui);
            let id = egui::Id::unique(("textstyle_oblique", st.doc_uid, &v.name));
            let validate = |t: &str| {
                t.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|a| a.is_finite() && a.abs() <= 85.0)
                    .ok_or_else(|| crate::tl!("The oblique angle must be between -85 and 85 degrees.").to_string())
            };
            if let Some(a) = checked_field(ui, id, &trimmed(v.oblique.to_degrees()), label.id, &mut st.numbers.oblique, &mut st.bad_input, validate) {
                v.oblique = a.to_radians();
            }
        });

        let mut vertical = v.vertical;
        Checkbox::new(Bind::bound(&mut vertical))
            .label(crate::tl!("Vertical"))
            .enabled(false)
            .tooltip(TooltipSpec::new("").disabled_text(crate::tl!("Vertical text isn't available yet.")))
            .show(ui);
    });
}

/// "AaBb123" set in `style`.
fn preview(ui: &mut egui::Ui, d: &Drawing, style: &TextStyle, size: egui::Vec2) {
    let (w, h) = (size.x.max(16.0) as u32, size.y.max(16.0) as u32);
    let mut hasher = std::hash::DefaultHasher::new();
    serde_json::to_string(style).unwrap_or_default().hash(&mut hasher);
    // The drawing area's color, as the theme and the user's model background give it.
    let bg = Tokens::get().canvas;
    (w, h, bg.to_array()).hash(&mut hasher);
    // A rescan, a font folder, a registered font, or FONTALT or FONTFALLBACK can change which font the
    // style names resolves to, as the canvas redraws for it
    (cadcraft_fonts::ttf::generation(), cadcraft_fonts::shx::generation()).hash(&mut hasher);
    let key = hasher.finish();
    let id = egui::Id::unique(("textstyle_preview", w, h));
    let cached = ui.data(|m| m.get_temp::<(u64, egui::TextureHandle)>(id)).filter(|(k, _)| *k == key).map(|(_, t)| t);
    let tex = match cached {
        Some(t) => Some(t),
        None => sample(d, style, w, h, bg).map(|img| {
            let t = ui.ctx().load_texture("textstyle_preview", img, egui::TextureOptions::LINEAR);
            ui.data_mut(|m| m.insert_temp(id, (key, t.clone())));
            t
        }),
    };
    match tex {
        Some(t) => {
            // A drawn surface: named by the heading over it.
            crate::framework::preview(ui, &t, size);
        }
        None => {
            ui.allocate_space(size);
        }
    }
}

fn sample(d: &Drawing, style: &TextStyle, w: u32, h: u32, bg: egui::Color32) -> Option<egui::ColorImage> {
    let mut s = cadcraft_engine::Session::new();
    {
        let doc = s.doc_mut().ok()?;
        doc.text_styles = vec![TextStyle { name: "Preview".into(), ..style.clone() }].into();
        doc.linetypes.clone_from(&d.linetypes);
        let text = Text {
            insert: Default::default(),
            align_pt: None,
            height: 1.0,
            value: "AaBb123".into(),
            rotation: 0.0,
            width_factor: style.width_factor,
            oblique: style.oblique,
            style: "Preview".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: style.backwards,
            upside_down: style.upside_down,
        };
        doc.add(&Space::Model, Common::default(), EntityKind::Text(text)).ok()?;
    }
    let doc = s.doc().ok()?;
    let list = cadcraft_engine::render::build(doc, &Space::Model, &cadcraft_engine::render::Options::default());
    let view = cadcraft_engine::render::raster::View::fit(&list.bounds, w, h, 0.12);
    let background = cadcraft_color::Rgb(bg.r(), bg.g(), bg.b());
    let png = cadcraft_engine::render::raster::render_png(
        &list,
        &view,
        &cadcraft_engine::render::raster::RasterOptions { background, ..Default::default() },
    )?;
    let img = image::load_from_memory(&png).ok()?.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textstyle_panel_owns_a_clipped_control_but_not_a_sibling_panel() {
        let ctx = egui::Context::default();
        let mut st = State { in_panel: true, ..State::default() };
        let mut clipped = None;
        let mut other = None;
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.vertical(|ui| {
                st.layer = Some(ui.layer_id());
                st.panel_root = Some(ui.unique_id());
                let bounds = egui::Rect::from_min_size(ui.min_rect().min, vec2(150.0, 25.0));
                st.bounds = Some(bounds);
                ui.set_clip_rect(bounds);
                ui.add_space(80.0);
                clipped = Some(ui.button("Clipped control"));
            });
            other = Some(ui.button("Other panel control"));
        })
        .drop_without_applying_deltas();
        let clipped = clipped.unwrap();
        let other = other.unwrap();
        assert!(!st.bounds.unwrap().intersects(clipped.rect));
        assert_eq!(clipped.layer_id, other.layer_id, "shared layer");
        assert!(owns_widget(&ctx, &st, &clipped), "scrolling cannot take keyboard ownership");
        assert!(!owns_widget(&ctx, &st, &other), "a different panel must not take ownership");
    }

    #[test]
    fn textstyle_panel_keeps_the_draft_while_hidden_and_applies_through_the_command() {
        use egui_kittest::kittest::Queryable;
        let app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(vec2(500.0, 1000.0))
            .build_ui_state(|ui, app: &mut CadApp| panel(app, ui, false), app);
        h.run();
        h.get_by_label("Upside down").click();
        h.run();
        assert!(!h.state().session.doc().unwrap().text_style("Standard").unwrap().upside_down);
        h.state_mut().ui.dialog = Some("textstyle".into());
        h.run();
        h.state_mut().ui.dialog = None;
        h.run();
        h.get_by_label("Apply").click();
        h.run();
        assert!(h.state().session.doc().unwrap().text_style("Standard").unwrap().upside_down);
        h.state_mut().session.undo().unwrap();
        assert!(!h.state().session.doc().unwrap().text_style("Standard").unwrap().upside_down);
    }

    #[test]
    fn textstyle_panel_and_fallback_share_the_draft_through_rename() {
        use egui_kittest::kittest::{Queryable, by};
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("style", json!({"name":"Spare", "current":false})).unwrap();
        let mut h =
            egui_kittest::Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(1000.0, 1000.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    if app.ui.dialog.as_deref() == Some("textstyle") {
                        let mut open = true;
                        dialog(app, ui.ctx(), &mut open);
                        if !open {
                            app.ui.dialog = None;
                        }
                    } else {
                        panel(app, ui, false);
                    }
                },
                app,
            );
        h.run_steps(3);
        h.get(by().label("Spare").role(egui::accesskit::Role::Button)).click();
        h.run_steps(3);
        h.get_by_label("Upside down").click();
        h.run_steps(2);
        assert!(!h.state().session.doc().unwrap().text_style("Spare").unwrap().upside_down);
        h.state_mut().ui.dialog = Some("textstyle".into());
        h.run_steps(4);
        h.get(by().label("Rename").role(egui::accesskit::Role::Button)).click();
        h.run_steps(3);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.input_mut().events.push(egui::Event::Text("Renamed".into()));
        h.run_steps(2);
        h.get(by().label("OK").role(egui::accesskit::Role::Button)).click();
        h.run_steps(3);
        assert!(h.state().session.doc().unwrap().text_style("Spare").is_none());
        // The fallback is replaced while the same drawing remains active, as when opening is cancelled.
        h.state_mut().ui.dialog = None;
        h.run_steps(3);
        h.get_by_label("Apply").click();
        h.run_steps(3);
        assert!(h.state().session.doc().unwrap().text_style("Renamed").unwrap().upside_down);
    }

    #[test]
    fn a_font_named_without_its_extension_is_found_in_any_case() {
        let fonts = [FontEntry { family: "CADCraft Test Narrow".into(), style: "Regular".into(), file: "CADCRAFT-TEST-NARROW.TTF".into() }];
        for name in ["cadcraft-test-narrow", "CADCRAFT-TEST-NARROW", "cadcraft-test-narrow.ttf", "CADCraft Test Narrow"] {
            assert_eq!(face_of(name, &fonts), fonts.first(), "{name}");
        }
        assert!(face_of("cadcraft-test", &fonts).is_none());
        assert!(face_of("cadcraft-test-narrow.SHX", &fonts).is_none());
    }
}
