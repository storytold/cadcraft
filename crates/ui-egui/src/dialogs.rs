//! Dialogs: Drafting Settings, Drawing Units, About, command reference, blocks; dispatches the
//! Layer Properties Manager ([`crate::layers`]), Quick Select ([`crate::quick`]), Parameters
//! Manager ([`crate::parametric`]) and the style and settings managers ([`crate::managers`]).

use craft::behavior::ColumnWidth;
use craft::ui::buttons::Button;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Props, Show, ShowContainer, Sizing};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row};
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, NumberFit, TextField};
use egui::vec2;
use serde_json::json;

use crate::CadApp;

/// HostStyle runs a CAD form in a host region, outside Craft's column layout.
/// Offer the divider the whole column without making an autosized form wider.
pub(crate) fn rule(ui: &mut egui::Ui) {
    let width = if ui.is_sizing_pass() { ui.min_rect().width() } else { ui.available_width() };
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), egui::Sense::hover());
    craft::ui::display::Divider::horizontal().show_at(ui, rect);
}

/// Use the translated label itself as the width sample. Otherwise ordinary
/// text wraps at the column's initial width, even during ideal measurement.
pub(crate) fn grid_label(label: &'static str) -> Text {
    Text::new(label).sample(label)
}

/// A striped grid learns its column widths from the allocated cells. Give a
/// single-line control its natural size before the grid can wrap or elide it.
pub(crate) fn grid_cell<W: Show>(ui: &mut egui::Ui, mut widget: W) -> W::Output {
    let size = widget.measure_in(ui, craft::behavior::Proposal::Ideal);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    widget.show_at(ui, rect)
}

/// A compact single-choice row. The current drawing setting can differ from the
/// selected row in a manager, so bold and selected remain independent.
pub(crate) fn choice(ui: &mut egui::Ui, label: impl Into<String>, selected: bool, current: bool) -> craft::ui::buttons::ToggleButtonOutput {
    craft::ui::buttons::ToggleButton::new(label.into(), Bind::given(selected))
        .role(if current { TypeRole::BodyStrong } else { TypeRole::Body })
        .size(craft::theme::ControlSize::Sm)
        .sizing(Sizing::Content)
        .show(ui)
}

/// Whether an in-place edit trigger button was activated by a pointer double-click
/// or by a single non-pointer activation (keyboard Enter/Space or an AccessKit click).
/// A single pointer click returns `false` so mouse users still double-click to edit.
pub(crate) fn activated_for_edit(out: &craft::ui::buttons::ButtonOutput) -> bool {
    out.clicks >= 2 || out.response.double_clicked() || out.response.flags.contains(egui::response::Flags::FAKE_PRIMARY_CLICKED)
}

const TOOL_INSET: f32 = 16.0;

/// A tall tool may use the whole drawing window below its opening position.
/// This raises the cap only, so short forms still follow their contents.
pub(crate) fn tool_height(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().height() - TOOL_INSET).max(1.0)
}

/// Outcome of [`tool`] and [`placed_tool`]: the dialog's response and whether Escape should cancel
/// this dialog (including while an untouched Craft field inside it holds focus, unless a popup,
/// running drag or shortcut recorder took the Escape).
pub(crate) struct ToolOutput {
    pub response: egui::Response,
    pub escaped: bool,
}

/// Command dialogs share the drawing window and can stay open while the user works
/// in the drawing. Give each tool a stable scope even if its title or page changes.
pub(crate) fn tool<R>(ctx: &egui::Context, id: egui::Id, dialog: Dialog<'_>, body: impl FnMut(&mut egui::Ui) -> R) -> ToolOutput {
    // Match the first free corner of an egui drawing window. Only seed
    // the initial position, so moving the tool still works.
    let at = ctx.content_rect().left_top() + egui::Vec2::splat(TOOL_INSET);
    placed_tool(ctx, id, dialog.first_place(at, egui::Align2::LEFT_TOP), body)
}

/// A centred dialog or a tool whose position follows the drawing or pointer.
pub(crate) fn placed_tool<R>(ctx: &egui::Context, id: egui::Id, dialog: Dialog<'_>, body: impl FnMut(&mut egui::Ui) -> R) -> ToolOutput {
    let (mut host, placement) = ToolPlacement::mount(ctx, id);
    placement.show(&mut host, dialog, body)
}

/// Resolve the opening animation every pass, including when a settled tool
/// replays. A change to the opacity is itself an input to the tool.
#[derive(Clone, Copy, craft::ui::contract::MemoProps)]
pub(crate) struct ToolPlacement {
    id: egui::Id,
    opacity: f32,
    opening: bool,
}

impl ToolPlacement {
    pub(crate) fn mount(ctx: &egui::Context, id: egui::Id) -> (egui::Ui, Self) {
        let host = egui::Ui::new(ctx.clone(), id.with("host"), egui::UiBuilder::new());
        // These modeless forms are mounted only while open. A newly mounted
        // overlay has no previous (closed) value for its opacity to animate from.
        let fade = id.with("open");
        let opening = !craft::ui::runtime::overlay::is_open(ctx, id);
        if opening {
            ctx.animate_bool_with_time(fade, false, 0.0);
        }
        let opacity = ctx.animate_bool_with_time(fade, true, host.style().animation_time);

        (host, Self { id, opacity, opening })
    }

    pub(crate) fn show<R>(self, host: &mut egui::Ui, dialog: Dialog<'_>, mut body: impl FnMut(&mut egui::Ui) -> R) -> ToolOutput {
        let Self { id, opacity, opening } = self;
        let ctx = host.ctx().clone();
        let cap = tool_height(&ctx);
        // A CAD form can have stateful grids and edit drawing data. Run it once,
        // using the last real extent when the framework measures its dialog.
        let style = craft::ui::primitives::HostStyle::of(host);
        let focused_before = ctx.memory(|m| m.focused());
        let popups_open = !craft::ui::runtime::overlay::open_popups(&ctx).is_empty()
            || egui::Popup::is_any_open(&ctx)
            || craft::ui::runtime::overlay::any_open(&ctx, craft::ui::runtime::overlay::OpenFilter::Modal);
        let dragging = ctx.input(|i| i.pointer.any_down()) || ctx.dragged_id().is_some() || craft::ui::runtime::drag::started(&ctx) != 0;
        let recording = crate::keys::recording(&ctx);
        let mut body_layer = None;
        let output = dialog
            .id(id)
            .theme(crate::framework::dialog_theme())
            .modeless()
            .overlay(|mut layer| {
                // Keep the same working area below the ruled title. Only the opening
                // sizes we supply need the extra room. Craft measures the other forms.
                if let Some(size) = &mut layer.size {
                    let env = craft::ui::runtime::env::Env::of(host);
                    size.y += 2.0 * env.tokens.tokens().space.gap.stack;
                } else if opening {
                    // An auto-sized form needs its first real pass before HostStyle can measure its body.
                    ctx.request_discard("measure the form before presenting it");
                }
                layer.cap_floor(cap).focus(craft::ui::runtime::focus::FocusPolicy::PANE).opacity(opacity)
            })
            .show(host, |ui, _| {
                body_layer = Some(ui.layer_id());
                style.show(ui, id.with("form"), |ui| {
                    body(ui);
                });
            })
            .output;
        let in_dialog = |widget: egui::Id| body_layer.is_some_and(|layer| ctx.read_response(widget).is_some_and(|r| r.layer_id == layer));
        let focus_in_dialog = focused_before.is_some_and(in_dialog) || ctx.memory(|m| m.focused()).is_some_and(in_dialog);
        let escaped = output.closed == Some(craft::ui::runtime::overlay::CloseReason::Escape)
            || (!recording
                && !popups_open
                && !dragging
                && (crate::framework::escape_pressed(&ctx) || (focus_in_dialog && !craft::ui::runtime::keys::escape_places(&ctx).is_empty())));
        ToolOutput { response: output.response, escaped }
    }
}

fn page_strip(ui: &egui::Ui, title: &str) -> craft::ui::tabs::TabStrip<'static, usize> {
    use craft::ui::runtime::env::Env;
    use craft::ui::tabs::{DialogTabLook, TabStrip};
    TabStrip::new(title.to_owned()).kind(Env::of(ui).get::<DialogTabLook>().kind()).natural_height(true)
}

pub(crate) fn page_tabs_width(ui: &egui::Ui, title: &str, labels: &[&str]) -> f32 {
    page_strip(ui, title).ideal_width(ui, labels.iter().map(|label| craft::ui::tabs::Tab::new((*label).to_owned()))).ceil()
}

/// One tab stop for the pages of a tool, including the overflow menu
/// when a translated title does not fit. Page keys stay stable across locales.
pub(crate) fn page_tabs<const N: usize>(ui: &mut egui::Ui, title: &str, shown: usize, labels: [&str; N]) -> usize {
    use craft::behavior::{SelectionChange, keyed};
    use craft::ui::contract::{CollectionEvent, ShowCollection};
    use craft::ui::tabs::Tab;

    let pages: [_; N] = std::array::from_fn(|i| (i, labels[i]));
    let source = keyed(&pages, |p| p.0).with_text(|p| p.1.into());
    let strip = page_strip(ui, title).shown(shown).show_items(ui, &source, &mut |key, _| Tab::new(labels[*key].to_owned()).id_salt(*key));
    strip
        .picked
        .or_else(|| {
            strip.response.events.into_iter().find_map(|event| match event {
                CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => keys.last().copied(),
                _ => None,
            })
        })
        .unwrap_or(shown)
}

static BUILD_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Records the version the running build reports (workspace version, plus `+<label>` for a
/// downstream build). Set once at startup; later calls are ignored.
pub fn set_build_version(version: &str) {
    let _ = BUILD_VERSION.set(version.to_string());
}

/// The version shown in About and on the start screen; the workspace version until the app sets it.
pub fn build_version() -> &'static str {
    BUILD_VERSION.get().map_or(env!("CARGO_PKG_VERSION"), String::as_str)
}

/// A request to close the open dialog from outside it (⌘W).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Close {
    #[default]
    No,
    /// Take the keyboard from the dialog's field first, as a click on × does: a field keeps what
    /// was typed in it when it loses the keyboard, which takes one more pass of the dialog.
    Asked,
    Now,
}

/// Draw the open dialog (`app.ui.dialog`), the MTEXT editor and Quick Properties for this frame; a
/// dialog closed by its own button is cleared.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    crate::mtext_editor::show(app, ctx);
    crate::attentry::show(app, ctx);
    crate::qleaderdlg::show(app, ctx);
    crate::line_editor::show(app, ctx);
    crate::quick::quick_properties(app, ctx);
    crate::laywalkdlg::end_without_window(app);
    let close = std::mem::take(&mut app.close_dialog);
    if close == Close::Asked {
        app.close_dialog = Close::Now;
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        ctx.request_repaint();
    }
    // A request to scroll Drafting Settings dies with the window it was for.
    // Plain DSETTINGS queued after OSNAP does not inherit the request.
    if app.ui.dialog.as_deref() != Some("dsettings:osnap") {
        app.scroll_to_osnap = false;
        app.osnap_announced = None;
    }
    if !matches!(app.ui.dialog.as_deref(), Some("dsettings" | "dsettings:osnap")) {
        ctx.data_mut(|d| d.remove::<BadAngleList>(egui::Id::unique("dsettings_polaraddang_bad")));
    }
    let Some(d) = app.ui.dialog.clone() else { return };
    let mut open = close != Close::Now;
    match d.as_str() {
        "spacemouse" => crate::spacemouse::dialog(app, ctx, &mut open),
        "language" => language(app, ctx, &mut open),
        "layers" => crate::layers::dialog(app, ctx, &mut open),
        "qselect" => crate::quick::qselect_dialog(app, ctx, &mut open),
        "parameters" => crate::parametric::parameters_dialog(app, ctx, &mut open),
        "dsettings" | "dsettings:osnap" => dsettings(app, ctx, &mut open),
        "units" => units(app, ctx, &mut open),
        "saveas" => crate::saveas::dialog(app, ctx, &mut open),
        "hatch" => crate::hatchdlg::dialog(app, ctx, &mut open),
        "imageadjust" => crate::imagedlg::dialog(app, ctx, &mut open),
        "rename" => crate::renamedlg::dialog(app, ctx, &mut open),
        "array" => {
            crate::arraydlg::dialog(app, ctx, &mut open);
            // Hidden while a transparent command runs, it stays for when the array goes on.
            open |= app.array_dlg.is_some();
        }
        crate::laywalkdlg::DIALOG => crate::laywalkdlg::dialog(app, ctx, &mut open),
        "aliasedit" => crate::aliasdlg::dialog(app, ctx, &mut open),
        "find" => crate::finddlg::dialog(app, ctx, &mut open),
        crate::keys::DIALOG => crate::keys::dialog(app, ctx, &mut open),
        "about" => about(ctx, &mut open),
        "preview" => crate::exchange::dialog(app, ctx, &mut open),
        "publish" => crate::exchange::publish_dialog(app, ctx, &mut open),
        "pdfimport" => crate::exchange::pdf_dialog(app, ctx, &mut open),
        "exportsvg" => crate::exchange::svg_dialog(app, ctx, &mut open),
        "commands" => commands(app, ctx, &mut open),
        "attedit" => crate::attedit::dialog(app, ctx, &mut open),
        "bedit" => crate::bedit::dialog(app, ctx, &mut open),
        "attdef" => crate::attdefdlg::dialog(app, ctx, &mut open),
        "authoring" => crate::bedit::authoring_dialog(app, ctx, &mut open),
        "wblock" => crate::wblock::dialog(app, ctx, &mut open),
        o if o == "stylesmanager" || o.starts_with("stylesmanager:") => crate::plotstyles::dialog(app, ctx, o, &mut open),
        o if o == "options" || o.starts_with("options:") => crate::options::dialog(app, ctx, o, &mut open),
        o if o.starts_with("textedit:") => crate::textdlg::dialog(app, ctx, o, &mut open),
        other => crate::managers::dialog(app, ctx, other, &mut open),
    }
    // A dialog that closed by opening another (Plot Preview back to Plot) keeps the new one.
    if !open && app.ui.dialog.as_deref() == Some(d.as_str()) {
        // Drafting Settings opened over the Array window (`'OSNAP`): that window comes back.
        app.ui.dialog = (d.starts_with("dsettings") && app.array_dlg.is_some()).then(|| "array".into());
    }
}

/// Drafting Settings window: snap/grid modes and spacing, isometric snap, polar tracking and object snaps, editing the session settings directly.
fn dsettings(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let settings = app.session.drafting_settings();
    let (mut snapunit, mut gridunit) = (settings.snapunit, settings.gridunit);
    let dialog = Dialog::new(crate::tl!("Drafting Settings")).least_width(craft::ui::contract::LeastWidth::Points(386)).opened(Bind::bound(open));
    // The dialog's own body scrolls for focus, not on request. Opened by OSNAP, the options scroll in
    // the area below instead, so they can move to Object Snap while the keyboard stays where it is.
    let for_osnap = app.ui.dialog.as_deref() == Some("dsettings:osnap");
    // 64 points hold the dialog's title and padding.
    let room = if for_osnap { (tool_height(ctx) - 64.0).max(1.0) } else { f32::INFINITY };
    tool(ctx, egui::Id::unique("Drafting Settings"), dialog, |ui| {
        egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
            let s = &mut app.session.settings;
            Text::new(crate::tl!("Snap and Grid")).role(TypeRole::Heading).show(ui);
            Checkbox::new(Bind::bound(&mut s.snapmode)).label(crate::tl!("Snap On (F9)")).show(ui);
            // SNAPSTYL: the isometric snap and grid (ISODRAFT).
            RadioGroup::new(crate::tl!("Snap and Grid"), Bind::bound(&mut s.isodraft)).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Radio::new(false).label(crate::tl!("Rectangular snap")).show(ui);
                    Radio::new(true).label(crate::tl!("Isometric snap")).show(ui);
                });
            });
            Row::new().show(ui, |ui, _| {
                let x_label = Text::new(crate::tl!("Snap X spacing")).show(ui);
                NumberField::named(crate::tl!("Snap X spacing"), Bind::bound(&mut snapunit.x).policy(craft::behavior::EditPolicy::OnCommit))
                    .step(0.05)
                    .step_keeps_decimals()
                    .max_decimals(9)
                    .range(0.0001..=1e6)
                    .sizing(Sizing::Content)
                    .fit(NumberFit::Value)
                    .show(ui)
                    .edit
                    .response
                    .labelled_by(x_label.id);
                let y_label = Text::new(crate::tl!("Y")).show(ui);
                NumberField::named(crate::tl!("Y"), Bind::bound(&mut snapunit.y).policy(craft::behavior::EditPolicy::OnCommit))
                    .step(0.05)
                    .step_keeps_decimals()
                    .max_decimals(9)
                    .range(0.0001..=1e6)
                    .sizing(Sizing::Content)
                    .fit(NumberFit::Value)
                    .show(ui)
                    .edit
                    .response
                    .labelled_by(y_label.id);
            });
            // SNAPTYPE and POLARDIST.
            RadioGroup::new(crate::tl!("Snap type"), Bind::bound(&mut s.polarsnap)).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Text::new(crate::tl!("Snap type")).show(ui);
                    Radio::new(false).label(crate::tl!("Grid snap")).show(ui);
                    Radio::new(true).label(crate::tl!("PolarSnap")).show(ui);
                });
            });
            ui.add_enabled_ui(s.polarsnap, |ui| {
                Row::new().show(ui, |ui, _| {
                    let label = Text::new(crate::tl!("Polar distance")).show(ui);
                    NumberField::named(crate::tl!("Polar distance"), Bind::bound(&mut s.polardist))
                        .step(0.05)
                        .step_keeps_decimals()
                        .max_decimals(9)
                        .range(0.0..=1e6)
                        .sizing(Sizing::Content)
                        .fit(NumberFit::Value)
                        .show(ui)
                        .edit
                        .response
                        .labelled_by(label.id);
                });
            });
            Checkbox::new(Bind::bound(&mut s.gridmode)).label(crate::tl!("Grid On (F7)")).show(ui);
            Row::new().show(ui, |ui, _| {
                let grid_label = Text::new(crate::tl!("Grid spacing")).show(ui);
                NumberField::named(crate::tl!("Grid spacing"), Bind::bound(&mut gridunit.x).policy(craft::behavior::EditPolicy::OnCommit))
                    .step(0.05)
                    .step_keeps_decimals()
                    .max_decimals(9)
                    .range(0.0..=1e6)
                    .sizing(Sizing::Content)
                    .fit(NumberFit::Value)
                    .show(ui)
                    .edit
                    .response
                    .labelled_by(grid_label.id);
                let major_label = Text::new(crate::tl!("Major line every")).show(ui);
                let major = NumberField::named(crate::tl!("Major line every"), Bind::given(f64::from(s.gridmajor)))
                    .range(1.0..=100.0)
                    .whole_only(true)
                    .max_decimals(0)
                    .sizing(Sizing::Content)
                    .show(ui)
                    .edit;
                major.response.labelled_by(major_label.id);
                if let Some(value) = major.events.landed() {
                    s.gridmajor = *value as u32;
                }
            });
            rule(ui);
            Text::new(crate::tl!("Polar Tracking")).role(TypeRole::Heading).show(ui);
            Checkbox::new(Bind::bound(&mut s.polarmode)).label(crate::tl!("Polar Tracking On (F10)")).show(ui);
            // POLARANG is held in radians and 15 or 30 come back as 14.999999999999998: round like
            // the additional angles, and write back only a newly picked angle.
            let current = (s.polarang.to_degrees() * 1e6).round() / 1e6;
            let mut picked = None;
            Row::new().show(ui, |ui, _| {
                let label = Text::new(crate::tl!("Increment angle")).show(ui);
                let angles = [90.0, 45.0, 30.0, 22.5, 18.0, 15.0, 10.0, 5.0].map(|a| Entry::new(a, format!("{a}")));
                let combo = crate::framework::select(crate::tl!("Increment angle"), Bind::given(current), &angles)
                    .unlisted_label(format!("{current}"))
                    .show(ui);
                combo.response.labelled_by(label.id);
                if let Some(&deg) = combo.events.committed().filter(|&&deg| deg != current) {
                    picked = Some(deg);
                }
            });
            if let Some(deg) = picked {
                s.polarang = deg.to_radians();
            }
            tracking_options(ui, s);
            rule(ui);
            let heading = Text::new(crate::tl!("Object Snap")).role(TypeRole::Heading).show(ui);
            // Not while the new window is still being measured: the scroll would be lost.
            if app.scroll_to_osnap && !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx()) {
                heading.scroll_to_me(Some(egui::Align::TOP));
                app.scroll_to_osnap = false;
                app.osnap_announced = Some(ui.ctx().cumulative_pass_nr());
            }
            // Focus stays where it is (a running command keeps the keyboard): a screen reader is told
            // where the window went instead. A new request is a new node, so it is said again.
            if let Some(pass) = app.osnap_announced {
                ui.push_id(pass, |ui| {
                    let note = Text::new(crate::tl!("Showing Object Snap settings")).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
                    ui.ctx().accesskit_node_builder(note.id, |node| node.set_live(egui::accesskit::Live::Polite));
                });
            }
            let mut on = s.osmode & cadcraft_engine::snap::mode::OFF == 0;
            if Checkbox::new(Bind::bound(&mut on)).label(crate::tl!("Object Snap On (F3)")).show(ui).response.changed() {
                if on {
                    s.osmode &= !cadcraft_engine::snap::mode::OFF;
                } else {
                    s.osmode |= cadcraft_engine::snap::mode::OFF;
                }
            }
            Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("osnap_grid").show(ui, |ui, _| {
                for (bit, name) in &cadcraft_engine::snap::mode::ALL {
                    let mut v = s.osmode & bit != 0;
                    if Checkbox::new(Bind::bound(&mut v)).label(crate::i18n::t(name).to_string()).show(ui).response.changed() {
                        if v {
                            s.osmode |= bit;
                        } else {
                            s.osmode &= !bit;
                        }
                    }
                }
            });
            rule(ui);
            Checkbox::new(Bind::bound(&mut s.dynmode)).label(crate::tl!("Enable Dynamic Input (F12)")).show(ui);
            // Pointer input format for second and next points (DYNPIFORMAT, DYNPICOORDS).
            ui.indent("dynpi", |ui| {
                ui.add_enabled_ui(s.dynmode, |ui| {
                    Text::new(crate::tl!("Second and next points:")).show(ui);
                    RadioGroup::new(crate::tl!("Coordinate format"), Bind::bound(&mut s.dynpi_cartesian)).show(ui, |ui, _| {
                        Row::new().show(ui, |ui, _| {
                            Radio::new(false).label(crate::tl!("Polar (distance < angle)")).show(ui);
                            Radio::new(true).label(crate::tl!("Cartesian (x, y)")).show(ui);
                        });
                    });
                    RadioGroup::new(crate::tl!("Coordinate origin"), Bind::bound(&mut s.dynpi_absolute)).show(ui, |ui, _| {
                        Row::new().show(ui, |ui, _| {
                            Radio::new(false).label(crate::tl!("Relative")).show(ui);
                            Radio::new(true).label(crate::tl!("Absolute")).show(ui);
                        });
                    });
                    // DYNPROMPT: the prompt and its options (Down Arrow) beside the cursor.
                    Checkbox::new(Bind::bound(&mut s.dynprompt)).label(crate::tl!("Show command prompting near the crosshairs")).show(ui);
                });
            });
            Checkbox::new(Bind::bound(&mut s.orthomode)).label(crate::tl!("Ortho (F8)")).show(ui);
            // An area that scrolls in the dialog's place keeps the focused option in view, as it does.
            if for_osnap
                && let Some(focused) = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id))
                && focused.layer_id == ui.layer_id()
                && focused.gained_focus()
            {
                focused.scroll_to_me(None);
            }
        })
    });
    // Drawing edits go through the same command as the CLI, including dirty state and undo.
    for (name, before, after) in [("SNAPUNIT", settings.snapunit, snapunit), ("GRIDUNIT", settings.gridunit, gridunit)] {
        if before != after {
            let _ = app.run("setvar", json!({ "name": name, "value": [after.x, after.y] }));
        }
    }
    if !*open {
        ctx.data_mut(|d| d.remove::<BadAngleList>(egui::Id::unique("dsettings_polaraddang_bad")));
    }
}

/// Rejected text kept in the Drafting Settings Additional angles field so a typing error stays
/// editable alongside its explanation instead of silently reverting to the saved list.
#[derive(Clone)]
struct BadAngleList {
    saved: String,
    text: String,
    error: String,
}

/// Parses an Additional angles list (degrees separated by `;`, up to ten entries) into radians,
/// returning a translated reason naming the first invalid entry or the ten-angle limit.
fn parse_additional_angles(text: &str) -> Result<Vec<f64>, String> {
    let mut angles = Vec::new();
    for token in text.split(';').map(str::trim).filter(|t| !t.is_empty()) {
        match token.parse::<f64>().ok().filter(|a| a.is_finite()) {
            Some(deg) => angles.push(deg.to_radians()),
            None => return Err(crate::tf!("{entry} is not a number.", entry = token)),
        }
    }
    if angles.len() > 10 {
        return Err(crate::tl!("Enter at most 10 angles.").to_string());
    }
    Ok(angles)
}

/// Checks an Additional angles list for [`Bind::check`], exposing any validation error through
/// the field's invalid state and accessibility description while still letting commit run.
fn check_additional_angles(text: &str) -> craft::ui::contract::Validity<String> {
    match parse_additional_angles(text) {
        Ok(_) => craft::ui::contract::Validity::Ok,
        Err(error) => craft::ui::contract::Validity::Error(craft::ui::runtime::env::Message::new(error)),
    }
}

/// The polar and object snap tracking options of Drafting Settings: additional angles
/// (POLARMODE bit 4, POLARADDANG), tracking on every polar angle (bit 2) and angles relative to
/// the last segment (bit 1).
fn tracking_options(ui: &mut egui::Ui, s: &mut cadcraft_engine::Settings) {
    use cadcraft_engine::snap::tracking::polarmode;
    fn flag(ui: &mut egui::Ui, flags: &mut u32, bit: u32, title: &'static str, off: &'static str, on: &'static str) {
        let mut selected = *flags & bit != 0;
        Text::new(title).show(ui);
        RadioGroup::new(title, Bind::bound(&mut selected)).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Radio::new(false).label(off).show(ui);
                Radio::new(true).label(on).show(ui);
            });
        });
        *flags = if selected { *flags | bit } else { *flags & !bit };
    }
    let mut additional = s.polar_flags & polarmode::ADDITIONAL != 0;
    let bad_id = egui::Id::unique("dsettings_polaraddang_bad");
    let shown = cadcraft_engine::sysvars::format_angle_list(&s.polaraddang);
    let mut bad = ui.data(|d| d.get_temp::<BadAngleList>(bad_id)).filter(|b| b.saved == shown);
    ui.horizontal(|ui| {
        let additional_label = Checkbox::new(Bind::bound(&mut additional)).label(crate::tl!("Additional angles")).show(ui).response;
        if additional_label.changed() {
            s.polar_flags ^= polarmode::ADDITIONAL;
        }
        // The list as typed (degrees separated by `;`), stored only when the edit is committed.
        let value = bad.as_ref().map_or_else(|| shown.clone(), |b| b.text.clone());
        let resp = TextField::new(crate::tl!("Additional angles"), Bind::given(value).check(|text| check_additional_angles(text)))
            .limit(None)
            .width_chars(15)
            .submits()
            .enabled(additional)
            .show(ui);
        let resp_id = resp.response.id;
        resp.response.labelled_by(additional_label.id);
        if !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx()) {
            if let Some(committed) = resp.events.committed() {
                match parse_additional_angles(committed) {
                    Ok(angles) => {
                        s.polaraddang = angles;
                        if bad.take().is_some() {
                            ui.ctx().request_repaint();
                        }
                    }
                    Err(error) => {
                        bad = Some(BadAngleList { saved: shown.clone(), text: committed.clone(), error });
                        ui.ctx().request_repaint();
                    }
                }
            } else if (resp.escaped || crate::framework::field_escaped(ui.ctx(), resp_id)) && bad.take().is_some() {
                ui.ctx().request_repaint();
            }
            if !additional {
                bad = None;
            }
            match &bad {
                Some(b) => ui.data_mut(|d| {
                    d.insert_temp(bad_id, b.clone());
                }),
                None => ui.data_mut(|d| d.remove::<BadAngleList>(bad_id)),
            }
        }
    });
    if let Some(b) = &bad {
        let error = Text::new(b.error.clone()).tone(craft::theme::variant::Tone::Bad).show(ui);
        ui.ctx().accesskit_node_builder(error.id, |node| node.set_live(egui::accesskit::Live::Polite));
    }
    flag(
        ui,
        &mut s.polar_flags,
        polarmode::TRACK_POLAR,
        crate::tl!("Object Snap Tracking Settings"),
        crate::tl!("Track orthogonally only"),
        crate::tl!("Track using all polar angle settings"),
    );
    flag(
        ui,
        &mut s.polar_flags,
        polarmode::RELATIVE,
        crate::tl!("Polar angle measurement"),
        crate::tl!("Absolute"),
        crate::tl!("Relative to last segment"),
    );
}

/// LUNITS values in the order the Type list shows them.
const LENGTH_TYPES: [(i64, &str); 5] = [(4, "Architectural"), (2, "Decimal"), (3, "Engineering"), (5, "Fractional"), (1, "Scientific")];
/// AUNITS values.
const ANGLE_TYPES: [(i64, &str); 5] = [(0, "Decimal Degrees"), (1, "Deg/Min/Sec"), (2, "Grads"), (3, "Radians"), (4, "Surveyor's Units")];
/// INSUNITS names, indexed by value (DXF Reference, header group code 70).
const INSERTION_UNITS: [&str; 25] = [
    "Unitless",
    "Inches",
    "Feet",
    "Miles",
    "Millimeters",
    "Centimeters",
    "Meters",
    "Kilometers",
    "Microinches",
    "Mils",
    "Yards",
    "Angstroms",
    "Nanometers",
    "Microns",
    "Decimeters",
    "Decameters",
    "Hectometers",
    "Gigameters",
    "Astronomical Units",
    "Light Years",
    "Parsecs",
    "US Survey Feet",
    "US Survey Inch",
    "US Survey Yard",
    "US Survey Mile",
];

/// A combo box over `(value, label)` options.
fn pick(ui: &mut egui::Ui, salt: &'static str, label: &'static str, value: &mut i64, options: &[(i64, String)]) {
    let entries = options.iter().map(|(v, name)| Entry::new(*v, name.clone())).collect::<Vec<_>>();
    crate::framework::select(label, Bind::bound(value), &entries).id_salt(salt).show(ui);
}

/// Length precision choices for a LUNITS format. Architectural (4) and Fractional (5) step through
/// binary fractions of an inch (LUPREC n is 1/2^n, 0 is whole inches); the other formats show a decimal sample.
fn length_precisions(lunits: i64) -> Vec<(i64, String)> {
    use cadcraft_engine::units::format_distance;
    if matches!(lunits, 4 | 5) {
        (0..=8).map(|p| (p, if p == 0 { "1\"".to_string() } else { format!("1/{}\"", 1i64 << p) })).collect()
    } else {
        (0..=8).map(|p| (p, format_distance(1.5, lunits, p))).collect()
    }
}

/// Drawing Units (UNITS): edits a copy of LUNITS/LUPREC/AUNITS/AUPREC/INSUNITS and applies it
/// through the `units` command on OK.
fn units(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    use cadcraft_engine::units::{format_angle, format_distance};
    let id = egui::Id::unique("units_dialog_values");
    // The copy is of one drawing: with another in front, the dialog starts from that one's units.
    let drawing = crate::palettes::drawing_id(app);
    let kept = ctx.data_mut(|d| d.get_temp::<(egui::Id, [i64; 5])>(id)).filter(|(of, _)| *of == drawing);
    let mut v = kept.map(|(_, v)| v).unwrap_or_else(|| {
        app.session
            .doc()
            .map(|d| {
                let h = &d.header;
                [h.i64("LUNITS", 2), h.i64("LUPREC", 4), h.i64("AUNITS", 0), h.i64("AUPREC", 0), h.i64("INSUNITS", 1)]
            })
            .unwrap_or([2, 4, 0, 0, 1])
    });
    let (mut apply, mut cancel) = (false, false);
    let title = crate::tl!("Drawing Units");
    crate::dialogs::tool(ctx, egui::Id::unique("Drawing Units"), Dialog::new(title.to_string()).opened(Bind::bound(open)), |ui| {
        let [lu, lp, au, ap, ins] = &mut v;
        let types = |t: &[(i64, &str)]| t.iter().map(|(k, l)| (*k, crate::i18n::t(l).to_string())).collect::<Vec<_>>();
        egui::Grid::new("units_grid").num_columns(2).min_col_width(180.0).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            Text::new(crate::tl!("Length")).role(TypeRole::BodyStrong).show(ui);
            ui.end_row();
            Text::new(crate::tl!("Type")).show(ui);
            pick(ui, "units_lunits", crate::tl!("Type"), lu, &types(&LENGTH_TYPES));
            ui.end_row();
            Text::new(crate::tl!("Precision")).show(ui);
            pick(ui, "units_luprec", crate::tl!("Precision"), lp, &length_precisions(*lu));
            ui.end_row();
            Text::new(crate::tl!("Angle")).role(TypeRole::BodyStrong).show(ui);
            ui.end_row();
            Text::new(crate::tl!("Type")).show(ui);
            pick(ui, "units_aunits", crate::tl!("Type"), au, &types(&ANGLE_TYPES));
            ui.end_row();
            Text::new(crate::tl!("Precision")).show(ui);
            pick(
                ui,
                "units_auprec",
                crate::tl!("Precision"),
                ap,
                &(0..=8).map(|p| (p, format_angle(45f64.to_radians(), *au, p))).collect::<Vec<_>>(),
            );
            ui.end_row();
            Text::new(crate::tl!("Insertion scale")).role(TypeRole::BodyStrong).show(ui);
            ui.end_row();
            Text::new(crate::tl!("Units to scale inserted content")).show(ui);
            let names = INSERTION_UNITS.iter().enumerate().map(|(k, l)| (k as i64, crate::i18n::t(l).to_string())).collect::<Vec<_>>();
            pick(ui, "units_insunits", crate::tl!("Units to scale inserted content"), ins, &names);
            ui.end_row();
            Text::new(crate::tl!("Sample output")).role(TypeRole::BodyStrong).show(ui);
            ui.end_row();
            Text::new("").show(ui);
            Text::new(format!("{},{},{}", format_distance(1.5, *lu, *lp), format_distance(2.0039, *lu, *lp), format_distance(0.0, *lu, *lp)))
                .show(ui);
            ui.end_row();
            Text::new("").show(ui);
            Text::new(format_angle(45f64.to_radians(), *au, *ap)).show(ui);
            ui.end_row();
        });
        rule(ui);
        Row::new().show(ui, |ui, _| {
            apply = Button::new(crate::tl!("OK")).show(ui).clicked();
            cancel = Button::new(crate::tl!("Cancel")).show(ui).clicked();
        });
    });
    if apply {
        let [lu, lp, au, ap, ins] = v;
        let _ = app.run("units", json!({ "lunits": lu, "luprec": lp, "aunits": au, "auprec": ap, "insunits": ins }));
    }
    if apply || cancel || !*open {
        ctx.data_mut(|d| d.remove::<(egui::Id, [i64; 5])>(id));
        *open = false;
    } else {
        ctx.data_mut(|d| d.insert_temp(id, (drawing, v)));
    }
}

/// About window with About, Contributors and Models tabs, version, licence and project links.
fn about(ctx: &egui::Context, open: &mut bool) {
    let tab_id = egui::Id::unique("about_tab");
    // The credit tables need room for rows below their headings.
    let mut tab = ctx.data_mut(|d| d.get_temp::<u8>(tab_id)).unwrap_or(0);
    let height = if tab == 0 { 232.0 } else { 420.0 };
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("About CADCraft"),
        Dialog::new(crate::tl!("About CADCraft")).opened(Bind::bound(open)).resizable(true).overlay(|layer| layer.size(vec2(820.0, height))),
        |ui| {
            tab = page_tabs(
                ui,
                crate::tl!("About CADCraft"),
                usize::from(tab),
                [crate::tl!("About"), crate::tl!("Contributors"), crate::tl!("Models")],
            ) as u8;
            ui.data_mut(|d| d.insert_temp(tab_id, tab));
            rule(ui);
            match tab {
                1 => crate::credits::contributors_ui(ui),
                2 => crate::credits::models_ui(ui),
                _ => {
                    // The channel name, so a Nightly bug report names the channel it came from.
                    Text::new(crate::os_window::drawn_name()).role(TypeRole::Heading).show(ui);
                    Text::new(crate::tf!("Version {version}", version = build_version())).show(ui);
                    Text::new(crate::tl!("Computer-aided design and drafting: an open-source, clean-room CAD application written in pure Rust."))
                        .show(ui);
                    ui.add_space(6.0);
                    Text::new(crate::tl!("One of the Crafting Apps by the ArtCraft team and community.")).shade(Shade::Muted).show(ui);
                    craft::ui::buttons::Link::new("getartcraft.com/apps/cadcraft").url("https://getartcraft.com/apps/cadcraft").show(ui);
                    craft::ui::buttons::Link::new(crate::tl!("Join us on Discord")).url("https://discord.gg/artcraft").show(ui);
                    ui.add_space(6.0);
                    Text::new(crate::tl!("MIT OR Apache-2.0. Not affiliated with Autodesk, Inc."))
                        .role(TypeRole::Caption)
                        .shade(Shade::Faint)
                        .show(ui);
                }
            }
        },
    );
}

/// Command Reference window; filters commands by id or label (English or translated) and starts the clicked command after closing the dialog.
fn commands(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let mut start = None;
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("Command Reference"),
        Dialog::new(crate::tl!("Command Reference")).opened(Bind::bound(open)).resizable(true).overlay(|layer| layer.size(vec2(640.0, 480.0))),
        |ui| {
            let id = ui.scope_id().with("cmdfilter");
            let mut filter = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
            Row::new().show(ui, |ui, _| {
                let label = Text::new(crate::tl!("Filter")).show(ui);
                TextField::new(crate::tl!("Filter"), Bind::bound(&mut filter)).limit(None).keeps_on_escape().show(ui).response.labelled_by(label.id);
            });
            ui.data_mut(|d| d.insert_temp(id, filter.clone()));
            let f = filter.to_lowercase();
            egui::ScrollArea::both().show(ui, |ui| {
                egui::Grid::new("cmdref").striped(true).num_columns(3).show(ui, |ui| {
                    for c in cadcraft_engine::command_specs() {
                        if !f.is_empty()
                            && !c.id.contains(&f)
                            && !c.label.to_ascii_lowercase().contains(&f)
                            && !crate::i18n::t(c.label).to_lowercase().contains(&f)
                        {
                            continue;
                        }
                        if craft::ui::buttons::Link::new(c.id.to_ascii_uppercase()).show(ui).clicked() {
                            start = Some(c.id);
                        }
                        grid_cell(ui, grid_label(crate::i18n::t(c.label)));
                        Text::new((if c.aliases.is_empty() { String::new() } else { c.aliases.join(", ").to_ascii_uppercase() }).to_string())
                            .role(TypeRole::Caption)
                            .show(ui);
                        ui.end_row();
                    }
                });
            });
        },
    );
    if let Some(c) = start {
        app.ui.dialog = None;
        app.start(c);
    }
}

/// Interface Language combo; selecting a language runs `ui.language` with its code.
fn language(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("interface_language"),
        Dialog::new(crate::tl!("Interface Language")).opened(Bind::bound(open)),
        |ui| {
            let entries = crate::i18n::Preference::for_picker().into_iter().map(|p| Entry::new(p, p.name())).collect::<Vec<_>>();
            let current = app.ui.interface_language;
            let combo = crate::framework::select(crate::tl!("Interface language"), Bind::given(current), &entries).show(ui);
            if let Some(&preference) = combo.events.committed().filter(|&&p| p != current) {
                let _ = app.run("ui.language", serde_json::json!({"lang": preference.code()}));
                ui.ctx().request_repaint();
            }
        },
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn fractional_length_precisions_list_binary_fractions() {
        let labels = ["1\"", "1/2\"", "1/4\"", "1/8\"", "1/16\"", "1/32\"", "1/64\"", "1/128\"", "1/256\""];
        let want: Vec<(i64, String)> = labels.iter().enumerate().map(|(k, l)| (k as i64, l.to_string())).collect();
        assert_eq!(super::length_precisions(4), want);
        assert_eq!(super::length_precisions(5), want);
        assert_eq!(super::length_precisions(2).len(), 9);
    }
}
