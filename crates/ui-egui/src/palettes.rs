//! Tool Sets (left) and the Layers / Properties palettes (right).

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::EntityKind;
use craft::behavior::overlay::MinWidth;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::overlay::{Dismiss, OpenerEscape};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing, Trigger};
use craft::ui::display::{Shade, Text};
use craft::ui::form::{SliderField, SliderFieldLayout};
use craft::ui::popover::Popover;
use craft::ui::runtime::focus::Initial;
use craft::ui::text::TextField;
use egui::{Color32, Rect, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::CadApp;
use crate::icons::{self, Icon};
use crate::theme::Tokens;

/// Rows the engine describes (text, mtext, dimensions, layout viewports).
mod described;
#[cfg(test)]
mod layer_menu_tests;
/// The hatch pattern picker.
pub mod patterns;
/// The rows of one 3D polyline.
mod polyline3d;
/// The QuickCalc palette.
pub mod quickcalc;

type Tool = (Icon, &'static str, &'static str);

/// Tool Sets groups: (name, large tools, small tools).
pub const DRAFTING: &[(&str, &[Tool], &[Tool])] = &[
    (
        "Draw",
        &[
            (Icon::Line, "line", "Line"),
            (Icon::Polyline, "pline", "Polyline"),
            (Icon::Circle, "circle", "Circle"),
            (Icon::Rectangle, "rectang", "Rectangle"),
        ],
        &[
            (Icon::Arc, "arc", "Arc"),
            (Icon::Spline, "spline", "Spline"),
            (Icon::XLine, "xline", "Construction Line"),
            (Icon::Ray, "ray", "Ray"),
            (Icon::Ellipse, "ellipse", "Ellipse"),
            (Icon::Polygon, "polygon", "Polygon"),
            (Icon::Point, "point.multiple", "Multiple Point"),
            (Icon::Donut, "donut", "Donut"),
            (Icon::RevCloud, "revcloud", "Revision Cloud"),
            (Icon::Region, "region", "Region"),
            (Icon::Wipeout, "wipeout", "Wipeout"),
        ],
    ),
    ("Hatch", &[(Icon::Hatch, "hatch", "Hatch"), (Icon::Gradient, "gradient", "Gradient"), (Icon::Boundary, "boundary", "Boundary")], &[]),
    (
        "Block",
        &[
            (Icon::BlockCreate, "block", "Create Block"),
            (Icon::Insert, "insert", "Insert Block"),
            (Icon::BlockEdit, "bedit", "Block Editor"),
            (Icon::AttDef, "attdef", "Define Attributes"),
        ],
        &[],
    ),
    (
        "Modify",
        &[(Icon::Move, "move", "Move")],
        &[
            (Icon::Copy, "copy", "Copy"),
            (Icon::Rotate, "rotate", "Rotate"),
            (Icon::Trim, "trim", "Trim"),
            (Icon::Fillet, "fillet", "Fillet"),
            (Icon::ArrayRect, "arrayrect", "Rectangular Array"),
            (Icon::Mirror, "mirror", "Mirror"),
            (Icon::Scale, "scale", "Scale"),
            (Icon::Extend, "extend", "Extend"),
            (Icon::Offset, "offset", "Offset"),
            (Icon::ArrayPolar, "arraypolar", "Polar Array"),
            (Icon::Stretch, "stretch", "Stretch"),
            (Icon::Chamfer, "chamfer", "Chamfer"),
            (Icon::Explode, "explode", "Explode"),
            (Icon::Break, "break", "Break"),
            (Icon::Join, "join", "Join"),
            (Icon::Erase, "erase", "Erase"),
            (Icon::Lengthen, "lengthen", "Lengthen"),
            (Icon::MatchProp, "matchprop", "Match Properties"),
            (Icon::List, "rename", "Rename Drawing Objects..."),
        ],
    ),
    (
        "Text",
        &[(Icon::Text, "text", "Single Line Text"), (Icon::MText, "mtext", "Multiline Text")],
        &[(Icon::Table, "table", "Table"), (Icon::Search, "find", "Find and Replace")],
    ),
    (
        "Dimension",
        &[(Icon::DimLinear, "dimlinear", "Linear"), (Icon::DimAligned, "dimaligned", "Aligned")],
        &[
            (Icon::DimRadius, "dimradius", "Radius"),
            (Icon::DimDiameter, "dimdiameter", "Diameter"),
            (Icon::DimAngular, "dimangular", "Angular"),
            (Icon::DimArc, "dimarc", "Arc Length"),
            (Icon::DimOrdinate, "dimordinate", "Ordinate"),
            (Icon::DimBaseline, "dimbaseline", "Baseline"),
            (Icon::DimContinue, "dimcontinue", "Continue"),
            (Icon::QDim, "qdim", "Quick Dimension"),
        ],
    ),
    (
        "Leader",
        &[(Icon::MLeader, "mleader", "Multileader")],
        &[
            (Icon::AddLeader, "mleaderedit", "Add Leader"),
            (Icon::RemoveLeader, "mleaderedit.remove", "Remove Leader"),
            (Icon::AlignLeaders, "mleaderalign", "Align"),
        ],
    ),
    ("Table", &[(Icon::Table, "table", "Table")], &[]),
    (
        "Parametric",
        &[
            (Icon::Constraint, "autoconstrain", "Auto Constrain"),
            (Icon::DelConstraint, "delconstraint", "Delete Constraints"),
            (Icon::Parameters, "parameters", "Parameters Manager"),
        ],
        &[
            (Icon::Coincident, "gccoincident", "Coincident"),
            (Icon::Parallel, "gcparallel", "Parallel"),
            (Icon::Perpendicular, "gcperpendicular", "Perpendicular"),
            (Icon::Horizontal, "gchorizontal", "Horizontal"),
            (Icon::Vertical, "gcvertical", "Vertical"),
            (Icon::Tangent, "gctangent", "Tangent"),
            (Icon::Concentric, "gcconcentric", "Concentric"),
            (Icon::Equal, "gcequal", "Equal"),
            (Icon::Collinear, "gccollinear", "Collinear"),
            (Icon::Smooth, "gcsmooth", "Smooth"),
            (Icon::Symmetric, "gcsymmetric", "Symmetric"),
            (Icon::Fix, "gcfix", "Fix"),
            (Icon::DimLinear, "dclinear", "Linear"),
            (Icon::DimAligned, "dcaligned", "Aligned"),
            (Icon::DimAngular, "dcangular", "Angular"),
            (Icon::DimRadius, "dcradius", "Radius"),
            (Icon::DimDiameter, "dcdiameter", "Diameter"),
        ],
    ),
];

fn command_known(id: &str) -> bool {
    cadcraft_engine::find_command(id).is_some() || crate::menus::is_ui_command(id)
}

#[derive(Clone, Copy, Default)]
struct GearPopoverState {
    was_open: bool,
    by_pointer: bool,
    last_frame: u64,
}

/// Tool Sets strip with Drafting/Modeling tabs, their command buttons and the collapse control.
pub fn toolsets(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    egui::Frame::NONE.fill(t.panel).show(ui, |ui| {
        let r = ui.max_rect();
        let p = ui.painter().clone();
        // Tabs.
        let tab_h = 28.0;
        let mut x = r.left();
        for name in ["Drafting", "Modeling"] {
            let w = 92.0;
            let tr = Rect::from_min_size(pos2(x, r.top()), vec2(w, tab_h));
            let active = app.ui.toolset_tab == name;
            let resp = ui.interact(tr, ui.scope_id().with(("ts", name)), Sense::click());
            p.rect_filled(tr, 0.0, if active { t.tab_active } else { t.chrome });
            p.text(
                tr.center(),
                egui::Align2::CENTER_CENTER,
                crate::i18n::t(name),
                egui::FontId::proportional(13.5),
                if active { t.text } else { t.text_dim },
            );
            icons::describe_control(ui, &resp, crate::i18n::t(name), Some(active), true);
            if resp.clicked() {
                app.ui.toolset_tab = name.into();
            }
            x += w;
        }
        p.rect_filled(Rect::from_min_max(pos2(x, r.top()), pos2(r.right(), r.top() + tab_h)), 0.0, t.chrome);
        let cr = Rect::from_center_size(pos2(r.right() - 14.0, r.top() + tab_h / 2.0), vec2(14.0, 14.0));
        let cresp = ui.interact(cr, ui.scope_id().with("ts_collapse"), Sense::click());
        icons::paint(&p, cr, Icon::ChevronLeft, false);
        icons::describe_control(ui, &cresp, "Collapse Tool Sets", None, false);
        if cresp.on_hover_text(crate::tl!("Collapse Tool Sets")).clicked() {
            app.ui.show_toolsets = false;
        }
        let body = Rect::from_min_max(pos2(r.left(), r.top() + tab_h), r.max);
        let mut clicked: Option<&'static str> = None;
        let mut toggle_group = None;
        let mut tool_visible: Option<(String, bool)> = None;
        let mut restore: Vec<String> = Vec::new();
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let groups: &[(&str, &[Tool], &[Tool])] = if app.ui.toolset_tab == "Drafting" { DRAFTING } else { MODELING };
                for (name, large, small) in groups {
                    let collapsed = app.ui.collapsed_groups.iter().any(|g| g == name);
                    // Header.
                    let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                    let pp = ui.painter();
                    icons::paint(
                        pp,
                        Rect::from_center_size(pos2(hr.left() + 11.0, hr.center().y), vec2(11.0, 11.0)),
                        if collapsed { Icon::ChevronRight } else { Icon::ChevronDown },
                        false,
                    );
                    pp.text(
                        pos2(hr.left() + 22.0, hr.center().y),
                        egui::Align2::LEFT_CENTER,
                        crate::i18n::t(name),
                        egui::FontId::proportional(12.5),
                        t.text,
                    );
                    let gear = Rect::from_center_size(pos2(hr.right() - 12.0, hr.center().y), vec2(13.0, 13.0));
                    let gresp = ui.interact(gear, ui.scope_id().with(("ts_gear", name)), Sense::click());
                    icons::paint(pp, Rect::from_center_size(gear.center(), vec2(11.0, 11.0)), Icon::Gear, false);
                    icons::describe_control(ui, &hresp, name, Some(!collapsed), false);
                    let gear_label = crate::tf!("{name} options", name = crate::i18n::t(name));
                    icons::describe_control(ui, &gresp, &gear_label, None, false);
                    let gresp = gresp.on_hover_text(crate::tl!("Show and hide the tools of this category"));
                    if hresp.clicked() {
                        toggle_group = Some(name.to_string());
                    }
                    let hidden = |cmd: &str| app.ui.hidden_tools.iter().any(|h| h == cmd);
                    let gear_state_id = ui.scope_id().with(("ts_gear_state", name));
                    let frame = ui.ctx().cumulative_frame_nr();
                    let real = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx());
                    let mut gear_state = ui.data(|d| d.get_temp::<GearPopoverState>(gear_state_id)).unwrap_or_default();
                    if gear_state.was_open && gear_state.last_frame.saturating_add(1) < frame {
                        gear_state.was_open = false;
                    }
                    let popover = Popover::new(gear_label, Bind::kept())
                        .id_salt(("ts_gear_popup", name))
                        .overlay(|o| o.opened_by(&gresp, Trigger::Click))
                        .show(ui, |ui, cx| {
                            Text::new(crate::tl!("Show in Tool Sets")).show(ui);
                            for (_, cmd, tip) in large.iter().chain(small.iter()) {
                                let mut shown = !hidden(cmd);
                                if Checkbox::new(Bind::bound(&mut shown)).label((*tip).to_string()).show(ui).response.changed() {
                                    tool_visible = Some((cmd.to_string(), shown));
                                }
                            }
                            if Button::new(crate::tl!("Show All")).show(ui).clicked() {
                                restore = large.iter().chain(small.iter()).map(|(_, cmd, _)| cmd.to_string()).collect();
                                cx.request_close();
                            }
                        });
                    if real {
                        let open = craft::ui::contract::overlay::opened_from(ui.ctx(), gresp.id);
                        let closed = popover.output.closed;
                        if !gear_state.was_open && open {
                            gear_state.by_pointer = !gresp.flags.contains(egui::response::Flags::FAKE_PRIMARY_CLICKED)
                                && (ui.input(|i| i.pointer.primary_pressed())
                                    || gresp.is_pointer_button_down_on()
                                    || gresp.interact_pointer_pos().is_some());
                            crate::framework::note_popup_opened_in_frame(ui.ctx(), frame);
                        }
                        if (gear_state.was_open && !open) || closed.is_some() {
                            if gear_state.by_pointer
                                && !matches!(closed, Some(craft::ui::runtime::overlay::CloseReason::FocusLeft(_)))
                                && !craft::ui::runtime::overlay::any_open(ui.ctx(), craft::ui::runtime::overlay::OpenFilter::Modal)
                                && !crate::framework::popup_opened_in_frame(ui.ctx(), frame)
                            {
                                crate::framework::return_focus_to_drawing(ui.ctx());
                            }
                            gear_state.by_pointer = false;
                        }
                        gear_state.was_open = open;
                        gear_state.last_frame = frame;
                        ui.data_mut(|d| d.insert_temp(gear_state_id, gear_state));
                    }
                    if !collapsed {
                        ui.add_space(4.0);
                        // Large icons.
                        if !large.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(8.0);
                                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                                for (icon, cmd, tip) in large.iter() {
                                    if hidden(cmd) {
                                        continue;
                                    }
                                    ui.add_enabled_ui(command_known(cmd), |ui| {
                                        if icons::button(ui, *icon, 40.0, tip, false).clicked() {
                                            clicked = Some(cmd);
                                        }
                                    });
                                }
                            });
                        }
                        // Small icons, 8 per row.
                        let visible: Vec<Tool> = small.iter().copied().filter(|(_, cmd, _)| !hidden(cmd)).collect();
                        for row in visible.chunks(8) {
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.add_space(8.0);
                                ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                                for (icon, cmd, tip) in row.iter() {
                                    ui.add_enabled_ui(command_known(cmd), |ui| {
                                        if icons::button(ui, *icon, 23.0, tip, false).clicked() {
                                            clicked = Some(cmd);
                                        }
                                    });
                                }
                            });
                        }
                        ui.add_space(6.0);
                    }
                    let (sr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().hline(sr.x_range().shrink(6.0), sr.center().y, Stroke::new(1.0, t.border));
                }
            });
        });
        if let Some((cmd, shown)) = tool_visible {
            if shown {
                app.ui.hidden_tools.retain(|h| h != &cmd);
            } else if !app.ui.hidden_tools.contains(&cmd) {
                app.ui.hidden_tools.push(cmd);
            }
        }
        if !restore.is_empty() {
            app.ui.hidden_tools.retain(|h| !restore.contains(h));
        }
        if let Some(g) = toggle_group {
            if let Some(i) = app.ui.collapsed_groups.iter().position(|x| *x == g) {
                app.ui.collapsed_groups.remove(i);
            } else {
                app.ui.collapsed_groups.push(g);
            }
        }
        if let Some(c) = clicked {
            app.cmd.buffer.clear();
            app.start(c);
        }
    });
}

pub const MODELING: &[(&str, &[Tool], &[Tool])] = &[
    (
        "Primitives",
        &[(Icon::Blocks, "box", "Box"), (Icon::Circle, "cylinder", "Cylinder"), (Icon::Polygon, "pyramid", "Pyramid")],
        &[(Icon::Ellipse, "sphere", "Sphere"), (Icon::Donut, "torus", "Torus"), (Icon::Arc, "cone", "Cone")],
    ),
    (
        "Solid",
        &[(Icon::Extend, "extrude", "Extrude"), (Icon::Rotate, "revolve", "Revolve")],
        &[(Icon::Spline, "sweep", "Sweep"), (Icon::Offset, "loft", "Loft")],
    ),
    ("Boolean", &[(Icon::Join, "union", "Union"), (Icon::Trim, "subtract", "Subtract"), (Icon::Region, "intersect", "Intersect")], &[]),
    ("View", &[(Icon::Orbit, "3dorbit", "Orbit"), (Icon::ZoomExtents, "zoom.extents", "Zoom Extents")], &[]),
];

fn section_header(ui: &mut egui::Ui, title: &str) -> Rect {
    let t = Tokens::get();
    let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    ui.painter().text(
        pos2(hr.left() + 10.0, hr.center().y),
        egui::Align2::LEFT_CENTER,
        crate::i18n::t(title),
        egui::FontId::proportional(14.0),
        t.text,
    );
    hr
}

fn swatch(p: &egui::Painter, r: Rect, c: Color) {
    let rgb = c.resolve(Color::Index(7), Color::Index(7));
    p.rect_filled(r, 1.0, Color32::from_rgb(rgb.0, rgb.1, rgb.2));
    p.rect_stroke(r, 1.0, Stroke::new(1.0, Color32::from_gray(30)), egui::StrokeKind::Inside);
}

/// The strip collapsed Tool Sets leave on the left edge, like a collapsed palette title bar:
/// without it the only way back was Window > Tool Sets (#1095). The whole strip expands them.
pub fn toolsets_strip(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    egui::Panel::left("cc_toolsets_strip").exact_size(22.0).resizable(false).frame(egui::Frame::NONE.fill(t.chrome)).show(ui, |ui| {
        let r = ui.max_rect();
        let resp = ui.interact(r, ui.scope_id().with("ts_expand"), Sense::click());
        icons::paint(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.top() + 14.0), vec2(14.0, 14.0)), Icon::ChevronRight, false);
        icons::describe_control(ui, &resp, "Expand Tool Sets", None, false);
        if resp.on_hover_text(crate::tl!("Tool Sets")).clicked() {
            let _ = app.run("ui.toggle.toolsets", json!({"on": true}));
        }
    });
}

/// Right palette panel (Layers/Blocks/Properties icon strip and collapse control) containing the Layers and Properties sections.
pub fn right_palettes(app: &mut CadApp, ui: &mut egui::Ui) {
    if !app.ui.show_palettes {
        return;
    }
    let t = Tokens::get();
    egui::Panel::right("cc_palettes").exact_size(300.0).resizable(false).frame(egui::Frame::NONE.fill(t.panel)).show(ui, |ui| {
        let r = ui.max_rect();
        // Palette icon tabs.
        let p = ui.painter().clone();
        let tab_h = 30.0;
        p.rect_filled(Rect::from_min_size(r.min, vec2(r.width(), tab_h)), 0.0, t.chrome);
        for (i, icon) in [Icon::Layers, Icon::Blocks, Icon::Properties].iter().enumerate() {
            let br = Rect::from_center_size(pos2(r.left() + 30.0 + i as f32 * 52.0, r.top() + tab_h / 2.0), vec2(20.0, 20.0));
            icons::paint(&p, br, *icon, false);
        }
        let cr = Rect::from_center_size(pos2(r.right() - 14.0, r.top() + tab_h / 2.0), vec2(14.0, 14.0));
        let cresp = ui.interact(cr, ui.scope_id().with("palettes_collapse"), Sense::click());
        icons::paint(&p, cr, Icon::ChevronRight, false);
        icons::describe_control(ui, &cresp, "Collapse Palettes", None, false);
        if cresp.on_hover_text(crate::tl!("Collapse Palettes")).clicked() {
            app.ui.show_palettes = false;
        }
        let body = Rect::from_min_max(pos2(r.left(), r.top() + tab_h), r.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                layers_section(app, ui);
                ui.add_space(8.0);
                properties_section(app, ui);
            });
        });
    });
}

/// One of a layer row's On/Off, Freeze/Thaw or Lock/Unlock buttons, named with the layer as well,
/// so a screen reader tells the rows' buttons apart.
fn layer_row_icon(ui: &mut egui::Ui, icon: Icon, tip: &str, layer: &str) -> egui::Response {
    let r = crate::layers::state_button(ui, icon, 18.0, tip, false);
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, false, format!("{}, {layer}", crate::i18n::t(tip))));
    r
}

/// This popup mixes a CAD swatch with Craft controls. The framework routes
/// the keys to a focused row before the host reads its own input.
fn layer_key(ctx: &egui::Context) -> Option<egui::Key> {
    craft::ui::runtime::keys::pass_events(ctx).into_iter().find_map(|(_, event)| match event {
        egui::Event::Key { key, pressed: true, repeat, modifiers, .. } if !modifiers.any() && (!repeat || key != egui::Key::Enter) => Some(key),
        _ => None,
    })
}

/// Up and Down in the current layer list move the focus from layer name to layer name, scrolling
/// it into view, instead of down a column of row buttons (#3400). From the combo, Down goes to the
/// current layer. `rows` holds each row's name and whether anything in the row has the focus.
fn arrow_through_layer_names(
    ui: &mut egui::Ui,
    rows: &[(egui::Response, bool)],
    combo_focused: bool,
    current: Option<usize>,
    key: Option<egui::Key>,
) {
    let step = match key {
        Some(egui::Key::ArrowDown) => 1,
        Some(egui::Key::ArrowUp) => -1,
        _ => return,
    };
    if rows.is_empty() {
        return;
    }
    let target = match rows.iter().position(|(_, focused)| *focused) {
        Some(i) => i.saturating_add_signed(step).min(rows.len() - 1),
        None if combo_focused && step > 0 => current.unwrap_or(0),
        None => return,
    };
    let label = &rows[target].0;
    ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    use craft::ui::runtime::focus::{self, FocusTarget};
    focus::request(ui.ctx(), FocusTarget::Id(label.id));
    label.scroll_to_me(None);
}

/// Close a layer-combo popover on the first Escape when the drawing or the raw egui combo opener
/// kept focus (`Initial::Keep`): both leave Escape in egui's input so Craft's popup dismissal never
/// sees it (and egui clears focus in `begin_pass` without a focus-lock filter), while leaving
/// Escape unconsumed lets the drawing cancel its command or selection too.
fn close_layer_popover_on_egui_escape(ui: &egui::Ui, opener_id: egui::Id, popover_id: egui::Id) {
    let ctx = ui.ctx();
    let real = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ctx);
    let drawing = crate::framework::drawing_id();
    let held_focus = |id| ctx.memory(|m| m.has_focus(id) || (m.focused().is_none() && m.had_focus_last_frame(id)));
    if real
        && (held_focus(drawing) || held_focus(opener_id))
        && craft::ui::runtime::overlay::top(ctx) == Some(popover_id)
        && crate::framework::escape_pressed(ctx)
    {
        craft::ui::runtime::overlay::request_close(ctx, popover_id, craft::ui::runtime::overlay::CloseReason::Escape);
    }
}

/// Tallest a drop-down list of layers (or linetypes) grows before it scrolls.
const LAYER_MENU_HEIGHT: f32 = 300.0;

/// The saved layer state the state box names: the one last restored in this drawing (`picked`, by
/// the palette, the Layer Properties Manager or the command line) while the layers still match it;
/// else, of the states the layers match, the one whose mask covers the most
/// properties (the first of equals), as a narrow state matches wherever a fuller one does; `None`
/// when no saved state matches. Returns its index in `d.layer_states`.
fn shown_layer_state(d: &cadcraft_doc::Drawing, picked: Option<&str>) -> Option<usize> {
    let applied = |s: &cadcraft_doc::LayerState| cadcraft_engine::cmd::layer_state_is_applied(d, s);
    if let Some(i) = picked.and_then(|p| d.layer_states.iter().position(|s| s.name == p)).filter(|&i| applied(&d.layer_states[i])) {
        return Some(i);
    }
    let covered = |s: &cadcraft_doc::LayerState| (s.mask & cadcraft_doc::LayerState::ALL & !512).count_ones();
    let mut best: Option<(usize, u32)> = None;
    for (i, s) in d.layer_states.iter().enumerate() {
        let n = covered(s);
        if best.is_none_or(|(_, b)| n > b) && applied(s) {
            best = Some((i, n));
        }
    }
    best.map(|(i, _)| i)
}

pub(crate) fn layers_section(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    section_header(ui, "Layers");
    // Layer tools row.
    let mut cmd = None;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
        for (icon, c, tip) in [
            (Icon::LayerProps, "ui.dialog.layers", "Layer Properties"),
            (Icon::MakeCurrent, "laymcur", "Make Object's Layer Current"),
            (Icon::LayerMatch, "laymch", "Match Layer"),
            (Icon::LayerPrev, "layerp", "Previous Layer"),
            (Icon::LayerIso, "layiso", "Isolate"),
            (Icon::LayerOff, "layoff", "Turn Off Layer"),
            (Icon::LayerFreeze, "layfrz", "Freeze Layer"),
            (Icon::LayerLock, "laylck", "Lock Layer"),
            (Icon::Unlock, "layulk", "Unlock Layer"),
        ] {
            if icons::button(ui, icon, 26.0, tip, false).clicked() {
                cmd = Some(c);
            }
        }
    });
    if let Some(c) = cmd {
        if c.starts_with("ui.") {
            app.start(c);
        } else {
            let _ = app.run(c, json!({}));
        }
    }
    ui.add_space(4.0);
    // Current layer combo.
    let Ok(d) = app.session.doc() else { return };
    let cur = d.header.str("CLAYER", "0");
    // By name, as the Layer Properties Manager lists them, not in the order they were made (#2858).
    let mut layers: Vec<(String, bool, bool, bool, Color)> = d.layers.iter().map(|l| (l.name.clone(), l.on, l.frozen, l.locked, l.color)).collect();
    layers.sort_by_key(|l| crate::layers::natural_lower(&l.0));
    let cur_info = layers.iter().find(|l| l.0.eq_ignore_ascii_case(&cur)).cloned();
    let mut restore_state: Option<String> = None;
    let picked_state = app.session.try_state().and_then(|st| st.restored_layer_state.clone());
    let mut set_current = None;
    let mut toggle: Option<(String, &str, bool)> = None;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let w = ui.available_width() - 10.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
        let p = ui.painter();
        p.rect_filled(rect, 3.0, t.control);
        if let Some((name, on, frozen, locked, color)) = &cur_info {
            let mut x = rect.left() + 6.0;
            for icon in [
                if *on { Icon::Bulb } else { Icon::BulbOff },
                if *locked { Icon::Lock } else { Icon::Unlock },
                if *frozen { Icon::Snowflake } else { Icon::Sun },
            ] {
                icons::paint(p, Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(16.0, 16.0)), icon, false);
                x += 18.0;
            }
            swatch(p, Rect::from_min_size(pos2(x + 2.0, rect.top() + 7.0), vec2(10.0, 10.0)), *color);
            p.text(pos2(x + 20.0, rect.center().y), egui::Align2::LEFT_CENTER, name, crate::theme::body(), t.text);
        }
        icons::paint(p, Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(12.0, 12.0)), Icon::ChevronDown, false);
        // The combo shows the current layer's name, so that is its name for screen readers too.
        if let Some((name, ..)) = &cur_info {
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
        }
        let combo_focused = resp.has_focus();
        let popover_id = ui.scope_id().with("layers_current_popover");
        close_layer_popover_on_egui_escape(ui, resp.id, popover_id);
        Popover::new(crate::tl!("Current layer"), Bind::kept())
            .id(popover_id)
            .initial_focus(Initial::Keep)
            .overlay(|o| o.opened_by(&resp, Trigger::Click).min_width(MinWidth::Points(w)).dismiss(Dismiss::new().opener_escape(OpenerEscape::Close)))
            .show(ui, |ui, _| {
                // Scrolls, so layers past the bottom of the screen can still be reached (#3400).
                egui::ScrollArea::vertical().id_salt("layers_current_menu").max_height(LAYER_MENU_HEIGHT).show(ui, |ui| {
                    let mut rows = Vec::with_capacity(layers.len());
                    let key = layer_key(ui.ctx());
                    for (name, on, frozen, locked, color) in &layers {
                        ui.horizontal(|ui| {
                            let on_off = layer_row_icon(ui, if *on { Icon::Bulb } else { Icon::BulbOff }, "On/Off", name);
                            if on_off.clicked() {
                                toggle = Some((name.clone(), "on", !*on));
                            }
                            let freeze = layer_row_icon(ui, if *frozen { Icon::Snowflake } else { Icon::Sun }, "Freeze/Thaw", name);
                            if freeze.clicked() {
                                toggle = Some((name.clone(), "frozen", !*frozen));
                            }
                            let lock = layer_row_icon(ui, if *locked { Icon::Lock } else { Icon::Unlock }, "Lock/Unlock", name);
                            if lock.clicked() {
                                toggle = Some((name.clone(), "locked", !*locked));
                            }
                            let (sr, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                            swatch(ui.painter(), sr, *color);
                            let row = crate::dialogs::choice(ui, name, name.eq_ignore_ascii_case(&cur), false);
                            let label = row.edit.response;
                            let focused = |r: &egui::Response| craft::ui::runtime::focus::is_focused(ui.ctx(), r.id) || r.has_focus();
                            if row.clicks > 0 || label.clicked() || (key == Some(egui::Key::Enter) && focused(&label)) {
                                set_current = Some(name.clone());
                            }
                            let focused = [&on_off, &freeze, &lock, &label].into_iter().any(focused);
                            rows.push((label, focused));
                        });
                    }
                    arrow_through_layer_names(ui, &rows, combo_focused, layers.iter().position(|l| l.0.eq_ignore_ascii_case(&cur)), key);
                });
            });
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let w = ui.available_width() - 10.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
        ui.painter().rect_filled(rect, 3.0, t.control);
        // A saved state the drawing's layers already match (every layer it names has the properties
        // its mask covers, as a restore would leave them) is the one shown, and the only row marked
        // in the list; with none, the layers are an unsaved state.
        let shown = shown_layer_state(d, picked_state.as_deref());
        let label: String = shown.map_or_else(|| crate::tl!("Unsaved Layer State").into(), |i| d.layer_states[i].name.clone());
        let combo_focused = resp.has_focus();
        // A long name is cut short before the chevron, and shown whole on hover.
        let mut job = egui::text::LayoutJob::simple_singleline(label.clone(), crate::theme::body(), t.text);
        job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 30.0).max(0.0));
        let galley = ui.painter().layout_job(job);
        let resp = if galley.elided { resp.on_hover_text(&label) } else { resp };
        ui.painter().galley(pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0), galley, t.text);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(12.0, 12.0)), Icon::ChevronDown, false);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &label));
        let popover_id = ui.scope_id().with("layer_states_popover");
        close_layer_popover_on_egui_escape(ui, resp.id, popover_id);
        Popover::new(crate::tl!("Layer States"), Bind::kept())
            .id(popover_id)
            .initial_focus(Initial::Keep)
            .overlay(|o| o.opened_by(&resp, Trigger::Click).min_width(MinWidth::Points(w)).dismiss(Dismiss::new().opener_escape(OpenerEscape::Close)))
            .show(ui, |ui, cx| {
                egui::ScrollArea::vertical().id_salt("layer_states_menu").max_height(LAYER_MENU_HEIGHT).show(ui, |ui| {
                    let mut rows = Vec::with_capacity(d.layer_states.len());
                    let key = layer_key(ui.ctx());
                    for (i, s) in d.layer_states.iter().enumerate() {
                        let choice = crate::dialogs::choice(ui, s.name.clone(), shown == Some(i), false);
                        let row = choice.edit.response;
                        let focused = craft::ui::runtime::focus::is_focused(ui.ctx(), row.id) || row.has_focus();
                        if choice.clicks > 0 || row.clicked() || (key == Some(egui::Key::Enter) && focused) {
                            restore_state = Some(s.name.clone());
                            cx.request_close();
                        }
                        rows.push((row, focused));
                    }
                    arrow_through_layer_names(ui, &rows, combo_focused, shown, key);
                    if d.layer_states.is_empty() {
                        Text::new(crate::tl!("No saved layer states")).shade(Shade::Muted).show(ui);
                    }
                });
            });
    });
    ui.add_space(4.0);
    let label = if app.ui.show_layer_list { "Hide Layer List" } else { "Show Layer List" };
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(160.0, 20.0), Sense::click());
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(rect.left() + 7.0, rect.center().y), vec2(11.0, 11.0)),
            if app.ui.show_layer_list { Icon::ChevronDown } else { Icon::ChevronRight },
            false,
        );
        ui.painter().text(pos2(rect.left() + 20.0, rect.center().y), egui::Align2::LEFT_CENTER, crate::i18n::t(label), crate::theme::body(), t.text);
        if resp.clicked() {
            app.ui.show_layer_list = !app.ui.show_layer_list;
        }
    });
    if app.ui.show_layer_list {
        ui.add_space(2.0);
        for (name, on, frozen, locked, color) in &layers {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                if crate::layers::state_button(ui, if *on { Icon::Bulb } else { Icon::BulbOff }, 18.0, "On/Off", false).clicked() {
                    toggle = Some((name.clone(), "on", !*on));
                }
                if crate::layers::state_button(ui, if *frozen { Icon::Snowflake } else { Icon::Sun }, 18.0, "Freeze/Thaw", false).clicked() {
                    toggle = Some((name.clone(), "frozen", !*frozen));
                }
                if crate::layers::state_button(ui, if *locked { Icon::Lock } else { Icon::Unlock }, 18.0, "Lock/Unlock", false).clicked() {
                    toggle = Some((name.clone(), "locked", !*locked));
                }
                let (sr, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                swatch(ui.painter(), sr, *color);
                let row = crate::dialogs::choice(ui, name, name.eq_ignore_ascii_case(&cur), false);
                let r = row.edit.response;
                if row.clicks > 0 {
                    set_current = Some(name.clone());
                }
                crate::shortcut_menus::attach_region(app, ui, &r, |app| crate::shortcut_menus::layer_entries(app, name));
            });
        }
    }
    if let Some(n) = set_current {
        let _ = app.run("layer.current", json!({ "name": n }));
    }
    if let Some(n) = restore_state {
        let _ = app.run("layerstate.restore", json!({ "name": n }));
    }
    if let Some((n, k, v)) = toggle {
        let (command, params) = crate::layers::state_action(ui.input(|i| i.modifiers.shift), &n, k, v);
        let _ = app.run(command, params);
    }
}

/// All Properties rows share the layer selector's trailing gutter, including
/// read-only values and fields supplied by the engine description.
fn property_line(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_max_width((ui.available_width() - 10.0).max(0.0));
        add(ui);
    });
}

/// Properties row: a right-aligned translated label in a 106-point layout box that exposes a Label node to accessibility and names the control added by `add`.
fn prop_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    data_row(ui, crate::i18n::t(label), add);
}

/// A Properties row labelled with the drawing's own text (an attribute tag), shown as it is: a
/// name that happens to match an interface string must not be translated.
fn data_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    let t = Tokens::get();
    property_line(ui, |ui| {
        let mut job = egui::text::LayoutJob::simple(label.to_string(), crate::theme::body(), t.text_dim, 106.0);
        job.halign = egui::Align::RIGHT;
        let galley = ui.painter().layout_job(job);
        let (lr, label_response) = ui.allocate_exact_size(vec2(118.0, galley.size().y.max(22.0)), Sense::hover());
        label_response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), label));
        ui.painter().galley(pos2(lr.right() - 6.0, lr.center().y - galley.size().y / 2.0), galley, t.text_dim);
        ui.label_inputs_by(label_response.id, add);
    });
}

fn value_box(ui: &mut egui::Ui, text: &str, combo: bool, enabled: bool) -> egui::Response {
    let t = Tokens::get();
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::click());
    ui.painter().rect_filled(rect, 2.0, if enabled { t.control } else { t.panel });
    if !enabled {
        ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, t.control), egui::StrokeKind::Inside);
    }
    ui.painter().text(
        pos2(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        crate::theme::body(),
        if enabled { t.text } else { t.text_faint },
    );
    if combo {
        icons::paint(ui.painter(), Rect::from_center_size(pos2(rect.right() - 10.0, rect.center().y), vec2(11.0, 11.0)), Icon::ChevronDown, false);
    }
    resp
}

/// Expose a painted value as static text for the described property row.
fn read_only_value_box(ui: &mut egui::Ui, text: &str, name: &str) -> egui::Response {
    let response = value_box(ui, text, false, false);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, response.enabled(), name));
    response
}

/// The Properties field being typed into, and the objects its rows were drawn for.
#[derive(Clone)]
struct Typing {
    field: egui::Id,
    objects: Vec<cadcraft_engine::doc::Handle>,
    /// The drawing's revision then.
    revision: u64,
}

/// Where a field says, each frame it has the keyboard, that it has it.
fn typing_field() -> egui::Id {
    egui::Id::unique("properties-typing-field")
}

/// Every Properties field calls this while it has the keyboard, so that the palette keeps its row
/// until the typed text is applied ([`objects_shown`]).
fn note_typing(ui: &egui::Ui) {
    // The Craft control and the text part that owns keyboard focus have distinct ids.
    // A selection change has to release the text part to finish the edit.
    if let Some(field) = ui.memory(|m| m.focused()) {
        ui.data_mut(|d| d.insert_temp(typing_field(), field));
    }
}

/// The objects whose rows the palette draws this frame: the selected ones. A field applies its text in
/// the frame it loses the keyboard, but the click that takes the keyboard away can also pick another
/// object before the palette is drawn. The rows then stay on the objects the text was typed for one
/// more frame, or their field would be gone, and the text with it (#4994). Not after Esc, which
/// drops the text, nor when the drawing changed as well: after an undo the text would edit the
/// drawing again and empty Redo.
fn objects_shown(ui: &egui::Ui, id: egui::Id, selected: Vec<cadcraft_engine::doc::Handle>, revision: u64) -> Vec<cadcraft_engine::doc::Handle> {
    let typing = ui.data_mut(|d| {
        d.remove::<egui::Id>(typing_field());
        let typing = d.get_temp::<Typing>(id);
        d.remove::<Typing>(id);
        typing
    });
    let Some(typing) = typing else { return selected };
    if typing.objects == selected {
        // In a window without the focus a field doesn't say it has the keyboard, but keeps its text.
        if ui.memory(|m| m.has_focus(typing.field)) {
            note_typing(ui);
        }
        return selected;
    }
    if typing.revision != revision || crate::framework::escape_pressed(ui.ctx()) {
        return selected;
    }
    ui.memory_mut(|m| m.surrender_focus(typing.field));
    ui.ctx().request_repaint();
    typing.objects
}

/// An editable numeric/text field that commits on Enter or focus loss.
fn edit_field(ui: &mut egui::Ui, label: &str, id: egui::Id, value: String) -> Option<String> {
    edit_field_varying(ui, label, id, value, false)
}

/// [`edit_field`] for a value that may differ between the selected objects: `value` is then only the
/// marker shown in the field, not a value of any object, so text typed into the field is committed
/// even when it equals the marker (it may be a real value), while a field left untouched is not.
fn edit_field_varying(ui: &mut egui::Ui, label: &str, id: egui::Id, value: String, varies: bool) -> Option<String> {
    // A command can set the drawing to the very value being typed and then undo it.
    // Keep the draft through that round trip, only while this field stays on screen.
    let draft = id.with("pending");
    let pass = ui.ctx().cumulative_pass_nr();
    let typed = ui.data(|d| d.get_temp::<(u64, String)>(draft)).filter(|(at, _)| *at + 1 >= pass);
    let pending = typed.is_some();
    let mut text = typed.map_or_else(|| value.clone(), |(_, text)| text);
    let te = id.with("te");
    let resp =
        TextField::new(crate::i18n::t(label).to_owned(), Bind::bound(&mut text)).id(te).sizing(Sizing::FillWidth).limit(None).submits().show(ui);
    if !resp.escaped && !resp.submitted && crate::framework::text_field_active(ui.ctx(), te) {
        if craft::ui::runtime::focus::is_focused(ui.ctx(), te) {
            note_typing(ui);
        }
        if pending || resp.events.value().is_some() {
            ui.data_mut(|d| d.insert_temp(draft, (pass, text)));
        }
        return None;
    }
    if resp.submitted {
        crate::framework::return_focus_to_drawing(ui.ctx());
    }
    ui.data_mut(|d| d.remove::<(u64, String)>(draft));
    let touched = pending || resp.events.value().is_some();
    (!resp.escaped && (pending || resp.events.committed().is_some()) && (text != value || (varies && touched))).then_some(text)
}

/// Text waiting in an attribute's Properties field, kept with the attribute it was typed into: a
/// reorder, an edit from elsewhere, or an undo can put another attribute in that place. The whole
/// row is kept, which holds the whole stored attribute (`AttributeRow::record`): two attributes can
/// share a tag, a value and even an insertion point, and still differ in text height, rotation,
/// justification, style or their own overrides, which a reorder of the block's definitions swaps.
#[derive(Clone)]
struct PendingAttr {
    row: cadcraft_engine::AttributeRow,
    text: String,
}

/// [`edit_field`] for the value of attribute `a`, which the drawing has where this row is. The
/// field is a place in the reference (addressed by index, which keeps attributes sharing a tag
/// apart), so the pending text stays bound to the attribute it was typed into: when the place
/// holds another one — any stored property differs, not only the tag, value and insertion point —
/// the text is dropped (and `stale` set) rather than written to it.
fn attr_field(ui: &mut egui::Ui, id: egui::Id, a: &cadcraft_engine::AttributeRow, stale: &mut bool) -> Option<String> {
    // A stale row may already have a commit queued. Retire its draft and leave the
    // replacement inert until the next pass.
    let replaced = take_stale_pending(ui, id, Some(a), stale);
    let pending = ui.data(|d| d.get_temp::<PendingAttr>(id));
    let mut buf = pending.map_or_else(|| a.value.clone(), |p| p.text);
    let te = id.with("te");
    let resp = TextField::new(a.tag.clone(), Bind::bound(&mut buf))
        .id(te)
        .edit_target(replaced)
        .enabled(!replaced)
        .sizing(Sizing::FillWidth)
        .limit(None)
        .submits()
        .show(ui);
    if replaced {
        return None;
    }
    let committed = resp.events.committed();
    if resp.submitted {
        crate::framework::return_focus_to_drawing(ui.ctx());
    }
    if !resp.submitted && committed.is_none() && crate::framework::text_field_active(ui.ctx(), te) {
        if craft::ui::runtime::focus::is_focused(ui.ctx(), te) {
            note_typing(ui);
        }
        ui.data_mut(|d| d.insert_temp(id, PendingAttr { row: a.clone(), text: buf }));
    } else {
        ui.data_mut(|d| d.remove::<PendingAttr>(id));
    }
    committed.filter(|text| **text != a.value).cloned()
}

/// Text waiting in a Properties field of several block references, kept with the values the references
/// had under that tag when it was typed: `seen` is a hash of each reference's value (and of which have the attribute), `shown` what the field showed.
#[derive(Clone)]
struct PendingMulti {
    seen: u64,
    shown: String,
    text: String,
}

/// [`edit_field`] for one tag of several block references. Pending text is bound to the values the
/// references had when it was typed: when any of them changed since (an ATTEDIT, an undo) the text
/// is dropped and `stale` set, as [`attr_field`] does for one reference, rather than written over the
/// new values.
fn several_attr_field(ui: &mut egui::Ui, id: egui::Id, tag: &str, shown: &str, seen: u64, stale: &mut bool) -> Option<String> {
    let te = id.with("te");
    let pending = ui.data(|d| d.get_temp::<PendingMulti>(id));
    let replaced = pending.as_ref().is_some_and(|p| p.seen != seen);
    let mut buf = match pending {
        Some(p) if replaced => {
            *stale |= p.text != p.shown;
            shown.to_owned()
        }
        Some(p) => p.text,
        None => shown.to_owned(),
    };
    let resp = TextField::new(tag.to_owned(), Bind::bound(&mut buf))
        .id(te)
        .edit_target(seen)
        .enabled(!replaced)
        .sizing(Sizing::FillWidth)
        .limit(None)
        .submits()
        .show(ui);
    let committed = resp.events.committed();
    if !replaced && resp.submitted {
        crate::framework::return_focus_to_drawing(ui.ctx());
    }
    if !replaced && !resp.submitted && committed.is_none() && crate::framework::text_field_active(ui.ctx(), te) {
        if craft::ui::runtime::focus::is_focused(ui.ctx(), te) {
            note_typing(ui);
        }
        ui.data_mut(|d| d.insert_temp(id, PendingMulti { seen, shown: shown.to_string(), text: buf }));
    } else {
        ui.data_mut(|d| d.remove::<PendingMulti>(id));
    }
    committed.filter(|text| !replaced && text.as_str() != shown).cloned()
}

/// Drop pending text when the row changed or disappeared. Return true if the field must ignore this frame's input.
fn take_stale_pending(ui: &mut egui::Ui, id: egui::Id, current: Option<&cadcraft_engine::AttributeRow>, stale: &mut bool) -> bool {
    let pending = ui.data(|d| d.get_temp::<PendingAttr>(id));
    if let Some(row) = current
        && pending.as_ref().is_none_or(|p| p.row == *row)
    {
        return false;
    }
    // Report it only when text the drawing does not have was waiting: merely focusing a field
    // loses nothing.
    if let Some(p) = pending {
        *stale |= p.text != p.row.value;
        ui.data_mut(|d| d.remove::<PendingAttr>(id));
    }
    let te = id.with("te");
    if crate::framework::text_field_active(ui.ctx(), te) {
        if let Some(widget) = ui.memory(|m| m.focused()) {
            ui.memory_mut(|m| m.surrender_focus(widget));
        }
        let menu = craft::ui::runtime::memory::sub(te, ("popup", craft::ui::contract::EDIT_MENU));
        if craft::ui::runtime::overlay::is_open(ui.ctx(), menu) {
            craft::ui::runtime::overlay::request_close(ui.ctx(), menu, craft::ui::runtime::overlay::CloseReason::Requested);
        }
    }
    true
}

/// Keep the previous row count for this reference so removed fields can release their pending text.
fn discard_removed_attr_fields(ui: &mut egui::Ui, count_id: egui::Id, field_id: impl Fn(usize) -> egui::Id, count: usize, stale: &mut bool) {
    let previous_count = ui.data_mut(|d| {
        if count == 0 {
            d.remove_temp::<usize>(count_id).unwrap_or_default()
        } else {
            std::mem::replace(d.get_temp_mut_or_default::<usize>(count_id), count)
        }
    });
    for i in count..previous_count {
        take_stale_pending(ui, field_id(i), None, stale);
    }
}

/// A committed numeric field read as the command line reads numbers (`36`, `3'`, `3'-6 1/2"`,
/// `6 1/2`). Text it can't read goes to `bad`, to be reported rather than dropped.
fn number(typed: Option<String>, bad: &mut Option<String>) -> Option<f64> {
    let typed = typed?;
    let v = cadcraft_engine::units::parse_distance(&typed);
    if v.is_none() {
        *bad = Some(typed);
    }
    v
}

/// Text typed into an attribute's field and still waiting there when the attributes changed is
/// dropped, not given to whichever attribute is in that place now; say so, as a rejected value
/// says so.
fn report_stale_attribute(app: &mut CadApp, stale: bool) {
    if stale {
        app.session.echo(crate::tl!("The attributes changed: the value was not applied."));
    }
}

/// Runs ATTEDIT for a Properties edit. A value with line breaks, or a multiline attribute, is not
/// changed among several references: say which, so a partial edit is not taken for a whole one.
fn run_attedit(app: &mut CadApp, p: Value) {
    if let Ok(r) = app.run("attedit", p)
        && let Some(tags) = r.get("multilineTags").and_then(Value::as_array)
    {
        let tags = tags.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        app.session.echo(crate::tf!("Not changed (edit them one reference at a time, in Edit Attributes): {tags}", tags = tags));
    }
}

/// Reports a numeric field the user typed that isn't a number; the field shows its value again.
fn report_bad(app: &mut CadApp, bad: Option<String>) {
    if let Some(text) = bad {
        app.session.echo(crate::tf!("Not a number or distance: {text}", text = text.trim()));
    }
}

/// Cached `Select` entry lists for a drawing revision and UI language, shared by Properties,
/// Quick Properties, and described property rows so closed pickers are not rebuilt every pass.
#[derive(Clone)]
pub(crate) struct DrawingChoiceLists {
    pub(crate) layers: Vec<Entry<String>>,
    pub(crate) linetypes: Vec<Entry<String>>,
    pub(crate) text_styles: Vec<Entry<String>>,
    pub(crate) dim_styles: Vec<Entry<String>>,
    pub(crate) mleader_styles: Vec<Entry<String>>,
    pub(crate) table_styles: Vec<Entry<String>>,
    pub(crate) described_linetypes: Vec<Entry<Value>>,
    pub(crate) described_text_styles: Vec<Entry<Value>>,
    pub(crate) described_dim_styles: Vec<Entry<Value>>,
    pub(crate) described_bools: Vec<Entry<Value>>,
    pub(crate) described_colors: Vec<Entry<Value>>,
    pub(crate) lineweights: Vec<Entry<Option<cadcraft_doc::Lineweight>>>,
}

/// Returns the cached choice lists for `(doc_uid, doc_revision, current_language)`, rebuilding only
/// when the drawing, its revision, or the UI language changes.
pub(crate) fn drawing_choice_lists(ctx: &egui::Context, uid: u64, revision: u64, d: &cadcraft_doc::Drawing) -> std::sync::Arc<DrawingChoiceLists> {
    use cadcraft_doc::Lineweight;
    let lang = crate::i18n::current_language();
    let key = (uid, revision, lang);
    let id = egui::Id::unique("properties-drawing-choice-lists");
    if let Some((cached_key, lists)) = ctx.data(|m| m.get_temp::<((u64, u64, &'static str), std::sync::Arc<DrawingChoiceLists>)>(id))
        && cached_key == key
    {
        return lists;
    }
    let mut layer_names: Vec<String> = d.layers.iter().map(|l| l.name.clone()).collect();
    layer_names.sort_by_key(|name| crate::layers::natural_lower(name));
    let layers = layer_names.into_iter().map(|n| Entry::new(n.clone(), n)).collect();

    let linetypes = [
        Entry::new("ByLayer".to_string(), crate::i18n::t("ByLayer").to_owned()),
        Entry::new("ByBlock".to_string(), crate::i18n::t("ByBlock").to_owned()),
    ]
    .into_iter()
    .chain(d.linetypes.iter().filter(|l| !["ByLayer", "ByBlock"].contains(&l.name.as_str())).map(|l| Entry::new(l.name.clone(), l.name.clone())))
    .collect();

    let text_styles = d.text_styles.iter().map(|s| Entry::new(s.name.clone(), s.name.clone())).collect();
    let dim_styles = d.dim_styles.iter().map(|s| Entry::new(s.name.clone(), s.name.clone())).collect();
    let mleader_styles = d.mleader_styles.iter().map(|s| Entry::new(s.name.clone(), s.name.clone())).collect();
    let table_styles = d.table_styles.iter().map(|s| Entry::new(s.name.clone(), s.name.clone())).collect();

    let described_linetypes = std::iter::once(Entry::new(json!("ByBlock"), crate::tl!("ByBlock").to_owned()))
        .chain(
            d.linetypes
                .iter()
                .filter(|l| !l.name.eq_ignore_ascii_case("ByLayer") && !l.name.eq_ignore_ascii_case("ByBlock"))
                .map(|l| Entry::new(json!(l.name), l.name.clone())),
        )
        .collect();
    let described_text_styles = d.text_styles.iter().map(|s| Entry::new(json!(s.name), s.name.clone())).collect();
    let described_dim_styles = d.dim_styles.iter().map(|s| Entry::new(json!(s.name), s.name.clone())).collect();
    let described_bools = vec![Entry::new(json!(true), crate::tl!("Yes").to_owned()), Entry::new(json!(false), crate::tl!("No").to_owned())];
    let described_colors = PALETTE_COLORS.iter().map(|(name, _)| Entry::new(json!(name), crate::i18n::t(name).to_owned())).collect();
    let lineweights = [Lineweight::ByLayer, Lineweight::ByBlock, Lineweight::Default]
        .into_iter()
        .chain(Lineweight::STANDARD.map(Lineweight::Mm100))
        .map(|weight| {
            let name = weight.name();
            Entry::new(Some(weight), crate::i18n::t(&name).to_owned())
        })
        .collect();

    let lists = std::sync::Arc::new(DrawingChoiceLists {
        layers,
        linetypes,
        text_styles,
        dim_styles,
        mleader_styles,
        table_styles,
        described_linetypes,
        described_text_styles,
        described_dim_styles,
        described_bools,
        described_colors,
        lineweights,
    });
    ctx.data_mut(|m| m.insert_temp(id, (key, lists.clone())));
    lists
}

/// Cached plot style table entries for Properties, invalidated when the drawing, its revision, or
/// the user's plot style folder generation changes (`cadcraft_doc::set_plot_style_folder`).
fn plot_style_table_entries(ctx: &egui::Context, uid: u64, revision: u64, d: &cadcraft_doc::Drawing) -> std::sync::Arc<Vec<Entry<String>>> {
    let key = (uid, revision, cadcraft_doc::plot_style_folder_generation());
    let id = egui::Id::unique("properties-plot-style-tables");
    if let Some((cached_key, entries)) = ctx.data(|m| m.get_temp::<((u64, u64, u64), std::sync::Arc<Vec<Entry<String>>>)>(id))
        && cached_key == key
    {
        return entries;
    }
    let entries: std::sync::Arc<Vec<Entry<String>>> = std::sync::Arc::new(
        std::iter::once("None".to_string()).chain(cadcraft_doc::plot_style_table_names(d)).map(|name| Entry::new(name.clone(), name)).collect(),
    );
    ctx.data_mut(|m| m.insert_temp(id, (key, entries.clone())));
    entries
}

fn shown_builtin(s: &str) -> String {
    if ["ByLayer", "ByBlock", "*VARIES*"].contains(&s) { crate::i18n::t(s).to_string() } else { s.to_string() }
}

/// The label names the field. Uses a prebuilt slice of entries; only a committed choice runs a command.
fn pick_menu_entries(ui: &mut egui::Ui, label: &str, current: &str, entries: &[Entry<String>]) -> Option<String> {
    pick_menu_entries_keyed(ui, label, label, current, entries)
}

/// Like [`pick_menu_entries`], with a separate `key` for popup state and widget id so a dynamic
/// block property whose name matches a General row (such as `Layer` or `Linetype`) does not collide
/// with it.
fn pick_menu_entries_keyed(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash + std::fmt::Debug + Copy,
    label: &str,
    current: &str,
    entries: &[Entry<String>],
) -> Option<String> {
    let pick = crate::framework::show_palette_select(ui, ("pick_menu", key), |ui, epoch| {
        crate::framework::select(crate::i18n::t(label).to_owned(), Bind::given(current.to_owned()), entries)
            .id_salt(("pick_menu", key, epoch))
            .size(craft::theme::ControlSize::Sm)
            .sizing(Sizing::FillWidth)
            .list_width(190.0)
            .unlisted_label(shown_builtin(current))
            .show(ui)
    });
    pick.events.committed().cloned()
}

/// The label names the field. Drawing names are displayed as stored, while
/// the built-in values are localized. Only a committed choice runs a command.
fn pick_menu(ui: &mut egui::Ui, label: &str, current: &str, items: impl IntoIterator<Item = String>) -> Option<String> {
    pick_menu_keyed(ui, label, label, current, items)
}

/// Like [`pick_menu`], with a separate `key` for popup state and widget id.
fn pick_menu_keyed(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash + std::fmt::Debug + Copy,
    label: &str,
    current: &str,
    items: impl IntoIterator<Item = String>,
) -> Option<String> {
    let entries = items
        .into_iter()
        .map(|it| {
            let text = shown_builtin(&it);
            Entry::new(it, text)
        })
        .collect::<Vec<_>>();
    pick_menu_entries_keyed(ui, key, label, current, &entries)
}

const PALETTE_COLORS: [(&str, i16); 9] =
    [("ByLayer", 256), ("ByBlock", 0), ("Red", 1), ("Yellow", 2), ("Green", 3), ("Cyan", 4), ("Blue", 5), ("Magenta", 6), ("White", 7)];

/// Lineweight commands take keywords or millimetres, while the document
/// keeps a lineweight in hundredths of a millimetre.
fn lineweight_menu(ui: &mut egui::Ui, current: &str, choices: &[Entry<Option<cadcraft_doc::Lineweight>>]) -> Option<Value> {
    use cadcraft_doc::Lineweight;
    let selected = [Lineweight::ByLayer, Lineweight::ByBlock, Lineweight::Default]
        .into_iter()
        .chain(Lineweight::STANDARD.map(Lineweight::Mm100))
        .find(|weight| weight.name() == current);
    let pick = crate::framework::show_palette_select(ui, "lineweight", |ui, epoch| {
        crate::framework::select(crate::tl!("Lineweight"), Bind::given(selected), choices)
            .id_salt(("lineweight", epoch))
            .size(craft::theme::ControlSize::Sm)
            .sizing(Sizing::FillWidth)
            .unlisted_label(crate::i18n::t(current).to_owned())
            .show(ui)
    });
    pick.events.committed().copied().flatten().map(|weight| match weight {
        Lineweight::Mm100(v) => json!(f64::from(v) / 100.0),
        _ => json!(weight.name()),
    })
}

/// The Closed row of several polylines: `closed` is "Yes", "No" or `*VARIES*`, untranslated so that a
/// change of language does not show stale text.
fn closed_menu(ui: &mut egui::Ui, closed: &str, ids: &[String], set: &mut Option<Value>) {
    prop_row(ui, "Closed", |ui| {
        let shown = if closed == VARIES { closed.to_string() } else { crate::i18n::t(closed).to_string() };
        if let Some(n) = pick_menu(ui, "Closed", &shown, ["Yes", "No"].map(|s| crate::i18n::t(s).to_string())) {
            *set = Some(json!({ "handles": ids, "closed": n == crate::i18n::t("Yes") }));
        }
    });
}

/// Like [`pick_menu`], but returns the picked item's position. Two items can carry the same
/// label — the Deg/Min/Sec precision samples do — so the label alone does not say which of
/// them was picked (#3691). `current_index` is the bound position for uniform selections, or `None`
/// for mixed selections (`*VARIES*`).
fn pick_menu_index(
    ui: &mut egui::Ui,
    label: &str,
    current_index: Option<usize>,
    current: &str,
    items: impl IntoIterator<Item = String>,
) -> Option<usize> {
    let entries = items.into_iter().enumerate().map(|(index, label)| Entry::new(index, label)).collect::<Vec<_>>();
    let selected = current_index.filter(|&index| index < entries.len()).unwrap_or(usize::MAX);
    let pick = crate::framework::show_palette_select(ui, ("pick_menu_index", label), |ui, epoch| {
        crate::framework::select(label.to_owned(), Bind::given(selected), &entries)
            .id_salt(("pick_menu_index", label, epoch))
            .size(craft::theme::ControlSize::Sm)
            .sizing(Sizing::FillWidth)
            .unlisted_label(current.to_owned())
            .show(ui)
    });
    pick.events.committed().copied()
}

/// A greyed value with no command behind it yet: visibly inert, never a silent dead button.
fn unavailable(ui: &mut egui::Ui, text: &str) {
    value_box(ui, crate::i18n::t(text), false, false).on_hover_text(crate::tl!("Not available yet"));
}

type Custom = Option<(String, Vec<cadcraft_engine::doc::dynblock::CustomProperty>)>;

/// The dynamic block name and custom properties of block reference `h`, worked out once per
/// drawing revision.
fn custom_properties(ui: &egui::Ui, app: &CadApp, h: cadcraft_engine::doc::Handle) -> Custom {
    let st = app.session.state().ok()?;
    let id = egui::Id::unique(("dynamic-block-custom", st.uid, st.revision, h));
    if let Some(c) = ui.data(|d| d.get_temp::<Custom>(id)) {
        return c;
    }
    let c = cadcraft_engine::doc::dynblock::custom_properties(&st.doc, h);
    ui.data_mut(|d| d.insert_temp(id, c.clone()));
    c
}

/// A greyed value computed from the geometry.
fn read_only(ui: &mut egui::Ui, text: &str) {
    value_box(ui, crate::i18n::t(text), false, false).on_hover_text(crate::tl!("Read-only"));
}

/// The All and My halves of the Properties header's segmented control, which ends at `right`:
/// 35 px each, wider where a label needs it (a Tamil "All" does), so labels never overlap.
fn segment_halves(right: f32, top: f32, all_width: f32, my_width: f32) -> (Rect, Rect) {
    let fit = |text: f32| (text + 12.0).max(35.0);
    let my = Rect::from_min_size(pos2(right - fit(my_width), top), vec2(fit(my_width), 18.0));
    let all = Rect::from_min_size(pos2(my.left() - fit(all_width), top), vec2(fit(all_width), 18.0));
    (all, my)
}

/// The selected handles by object type, together with their localized picker entries.
type SelectedTypes = std::sync::Arc<(Vec<(&'static str, Vec<cadcraft_engine::doc::Handle>)>, Vec<Entry<Option<usize>>>)>;

/// The objects in `sel` by type, in first-seen order, and their `Select` entries, worked out again
/// only when the drawing, its revision, the UI language or the selection changes: with thousands
/// of objects selected, looking each of them up every frame is slow.
fn selected_types(ui: &egui::Ui, app: &CadApp, sel: &[cadcraft_engine::doc::Handle]) -> Option<SelectedTypes> {
    use std::hash::{Hash, Hasher};
    let st = app.session.state().ok()?;
    let lang = crate::i18n::current_language();
    let mut hasher = std::hash::DefaultHasher::new();
    (st.uid, st.revision, lang, sel).hash(&mut hasher);
    let key = hasher.finish();
    let id = egui::Id::unique("properties-selected-types");
    if let Some((k, types)) = ui.data(|m| m.get_temp::<(u64, SelectedTypes)>(id))
        && k == key
    {
        return Some(types);
    }
    let mut types: Vec<(&'static str, Vec<cadcraft_engine::doc::Handle>)> = Vec::new();
    for h in sel {
        if let Some(e) = st.doc.entity(*h) {
            let n = e.kind.type_name();
            match types.iter_mut().find(|(t, _)| *t == n) {
                Some((_, hs)) => hs.push(*h),
                None => types.push((n, vec![*h])),
            }
        }
    }
    let count: usize = types.iter().map(|(_, hs)| hs.len()).sum();
    let entries = types
        .iter()
        .enumerate()
        .map(|(i, (ty, hs))| {
            let name = if count == 1 { crate::i18n::t(ty).to_string() } else { format!("{} ({})", crate::i18n::t(ty), hs.len()) };
            Entry::new(Some(i), name)
        })
        .collect();
    let types = SelectedTypes::new((types, entries));
    ui.data_mut(|m| m.insert_temp(id, (key, types.clone())));
    Some(types)
}

/// The Properties header: All/My, the selection-type filter and the PICKADD / Select Objects /
/// Quick Select buttons.
fn properties_header(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let hr = section_header(ui, "Properties");
    // All | My segmented control ("My" property sets don't exist yet).
    let (all_label, my_label) = (crate::tl!("All"), crate::tl!("My"));
    let width = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), crate::theme::small(), t.text).size().x;
    let (half, my) = segment_halves(hr.right() - 50.0, hr.top() + 4.0, width(all_label), width(my_label));
    ui.painter().rect_filled(half.union(my), 3.0, t.chrome_dark);
    ui.painter().rect_filled(if app.ui.properties_all { half } else { my }, 3.0, t.control);
    ui.painter().text(half.center(), egui::Align2::CENTER_CENTER, all_label, crate::theme::small(), t.text);
    ui.painter().text(my.center(), egui::Align2::CENTER_CENTER, my_label, crate::theme::small(), t.text_faint);
    ui.interact(my, ui.scope_id().with("prop_my"), Sense::hover()).on_hover_text(crate::tl!("My properties: not available yet"));
    let sel = app.session.selection();
    let pickadd = app.session.settings.pickadd;
    let Some(cached) = selected_types(ui, app, &sel) else { return };
    let (types, entries) = &*cached;
    let count: usize = types.iter().map(|(_, hs)| hs.len()).sum();
    let header = match (count, types.as_slice()) {
        (0, _) => crate::tl!("No selection").to_string(),
        (1, [(n, _)]) => crate::i18n::t(n).to_string(),
        (n, [(ty, _)]) => format!("{} ({n})", crate::i18n::t(ty)),
        (n, _) => format!("{} ({n})", crate::tl!("All")),
    };
    let mut run: Option<(&str, Value)> = None;
    let mut start: Option<&str> = None;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
        let w = (ui.available_width() - 88.0).max(60.0);
        let current = (entries.len() == 1).then_some(0);
        ui.allocate_ui(vec2(w, 20.0), |ui| {
            let kind = crate::framework::show_palette_select(ui, "properties_object_type", |ui, epoch| {
                crate::framework::select(crate::tl!("Object type"), Bind::given(current), entries)
                    .id_salt(("properties_object_type", epoch))
                    .size(craft::theme::ControlSize::Sm)
                    .sizing(Sizing::FillWidth)
                    .enabled(count > 0)
                    .unlisted_label(header)
                    .show(ui)
            });
            if let Some(Some(i)) = kind.events.committed() {
                let handles: Vec<_> = types[*i].1.iter().map(|h| h.hex()).collect();
                run = Some(("select", json!({ "handles": handles })));
            }
        });
        let tip = if pickadd {
            crate::tl!("Toggle PICKADD (on: picks add to the selection)")
        } else {
            crate::tl!("Toggle PICKADD (off: each pick replaces the selection)")
        };
        if icons::button(ui, Icon::PickAdd, 22.0, tip, pickadd).clicked() {
            run = Some(("setvar", json!({ "name": "PICKADD", "value": i32::from(!pickadd) })));
        }
        if icons::button(ui, Icon::SelectObjects, 22.0, crate::tl!("Select Objects"), false).clicked() {
            start = Some("select");
        }
        if icons::button(ui, Icon::QuickSelect, 22.0, crate::tl!("Quick Select"), false).clicked() {
            start = Some("ui.dialog.qselect");
        }
    });
    if let Some((c, p)) = run {
        let _ = app.run(c, p);
    }
    if let Some(c) = start {
        app.start(c);
    }
}

/// What the palette shows for a property that differs between the selected objects.
const VARIES: &str = "*VARIES*";

/// What the palette works out from the selection, for one drawing revision and one selection.
#[derive(Default)]
struct SelectionValues {
    key: u64,
    ids: std::sync::Arc<Vec<String>>,
    values: std::collections::HashMap<&'static str, Box<dyn std::any::Any + Send + Sync>>,
}

/// The shared handle to a [`SelectionValues`], kept in `ui.data` between frames.
#[derive(Clone, Default)]
struct SelectionMemo(std::sync::Arc<std::sync::Mutex<SelectionValues>>);

impl SelectionMemo {
    /// The value kept under `key`, worked out by `f` the first time.
    fn get<T: Clone + Send + Sync + 'static>(&self, key: &'static str, f: impl FnOnce() -> T) -> T {
        let mut m = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(v) = m.values.get(key).and_then(|v| v.downcast_ref::<T>()) {
            return v.clone();
        }
        let v = f();
        m.values.insert(key, Box::new(v.clone()));
        v
    }

    /// The selected handles as hex strings, as `properties.set` takes them.
    fn ids(&self) -> std::sync::Arc<Vec<String>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).ids.clone()
    }
}

/// The memo for the current drawing revision and selection; `extra` holds whatever else the shown
/// values depend on (units, angle settings).
fn selection_memo(ui: &egui::Ui, app: &CadApp, sel: &[cadcraft_engine::doc::Handle], extra: impl std::hash::Hash) -> SelectionMemo {
    use std::hash::{Hash, Hasher};
    let fresh = || {
        let ids = sel.iter().map(|h| h.hex()).collect();
        SelectionMemo(std::sync::Arc::new(std::sync::Mutex::new(SelectionValues { ids: std::sync::Arc::new(ids), ..Default::default() })))
    };
    let Ok(st) = app.session.state() else { return fresh() };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (st.uid, st.revision, extra, sel).hash(&mut hasher);
    let key = hasher.finish();
    let id = egui::Id::unique("properties-selection-memo");
    if let Some(memo) = ui.data(|d| d.get_temp::<SelectionMemo>(id))
        && memo.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).key == key
    {
        return memo;
    }
    let memo = fresh();
    memo.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).key = key;
    ui.data_mut(|d| d.insert_temp(id, memo.clone()));
    memo
}

/// Separates what a numeric row shows from the value it was worked out from, so that two objects
/// whose values differ by less than the display shows still count as different. The value is
/// compared to 12 significant digits, which keeps float noise (a length that comes out as
/// 5.000000000000001) from reading as a difference.
const EXACT_SEP: char = '\u{1f}';

/// `shown`, tagged with the number `v` it was formatted from. Round-off next to zero (a Delta Y
/// of 1.2e-16 on a level line) is tagged as zero, since 12 significant digits of it are noise.
fn exact(shown: String, v: f64) -> String {
    let v = if v.abs() < 1e-12 { 0.0 } else { v };
    format!("{shown}{EXACT_SEP}{:.11e}", v + 0.0)
}

/// What a row shows of a value that [`exact`] tagged (a plain string is shown as it is, also one
/// that holds the separator: only a tail that reads as the tagged number is taken off).
fn shown_part(s: &str) -> String {
    match s.rsplit_once(EXACT_SEP) {
        Some((shown, tag)) if tag.parse::<f64>().is_ok() => shown.to_string(),
        _ => s.to_string(),
    }
}

/// The Properties palette's Plot style table row for `sheet`: its menu ends in New..., and Edit...
/// beside it opens the table. Returns the Plot Style Manager to open: the table to select, or the
/// sheet a new table is for.
fn plot_style_table_row(
    ui: &mut egui::Ui,
    uid: u64,
    revision: u64,
    d: &cadcraft_doc::Drawing,
    sheet: &str,
    current: &str,
    act: &mut dyn FnMut(&'static str, Value),
) -> Option<(Option<String>, Option<crate::plotstyles::Assign>)> {
    let current = current.trim();
    let mut manager = None;
    prop_row(ui, "Plot style table", |ui| {
        let shown = if current.is_empty() { "None".to_string() } else { current.to_string() };
        let entries = plot_style_table_entries(ui.ctx(), uid, revision, d);
        let width = (ui.available_width() - 65.0).max(40.0);
        ui.allocate_ui(vec2(width, 20.0), |ui| {
            let table = crate::framework::show_palette_select(ui, ("properties_plot_table", sheet), |ui, epoch| {
                crate::framework::select(crate::tl!("Plot style table"), Bind::given(shown.clone()), &entries)
                    .id_salt(("properties_plot_table", sheet, epoch))
                    .unlisted_label(shown)
                    .size(craft::theme::ControlSize::Sm)
                    .sizing(Sizing::FillWidth)
                    .list_width(190.0)
                    .list_actions(|ui, _| {
                        let create = Button::new(crate::tl!("New...")).sizing(Sizing::FillWidth).show(ui).clicked();
                        if create {
                            manager = Some((None, Some(crate::plotstyles::Assign::Page(sheet.to_string()))));
                        }
                        create
                    })
                    .show(ui)
            });
            if let Some(name) = table.events.committed() {
                act("pagesetup", json!({"layout":sheet,"plotStyleTable":name}));
            }
        });
        let edit = Button::new(crate::tl!("Edit..."))
            .enabled(!current.is_empty() && !cadcraft_doc::no_plot_style_table(current))
            .size(craft::theme::ControlSize::Sm)
            .show(ui)
            .response
            .on_hover_text(crate::tl!("Edit this plot style table in the Plot Style Manager"));
        if edit.clicked() {
            manager = Some((Some(current.to_string()), None));
        }
    });
    manager
}

/// Compare the precision values before formatting: different DMS precisions can have the same sample.
fn shared_precision(d: &cadcraft_doc::Drawing, dims: &[&cadcraft_doc::Dimension], angular: bool, labels: &[String]) -> (Option<usize>, String) {
    let mut precisions = dims.iter().map(|dm| {
        let st = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
        usize::from(if angular { st.angular_decimals } else { st.decimals })
    });
    let Some(n) = precisions.next().filter(|n| precisions.all(|value| value == *n)) else {
        return (None, VARIES.into());
    };
    let shown = labels.get(n).cloned().unwrap_or_else(|| n.to_string());
    (Some(n), shown)
}

#[cfg(test)]
fn shared_precision_sample(d: &cadcraft_doc::Drawing, dims: &[&cadcraft_doc::Dimension], angular: bool, labels: &[String]) -> String {
    shared_precision(d, dims, angular, labels).1
}

/// The precision labels of several selected dimensions when every one of them shows its
/// measurement in the same unit format — DIMLUNIT, or DIMAUNIT for an angular dimension — as
/// samples in that format (#3691); `None` when their units differ, so callers keep plain numbers.
pub(crate) fn selected_precision_labels(d: &cadcraft_doc::Drawing, dims: &[&cadcraft_doc::Dimension]) -> Option<Vec<String>> {
    let mut units = dims.iter().map(|dm| {
        let st = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
        let angular = matches!(dm.kind, cadcraft_doc::DimKind::Angular | cadcraft_doc::DimKind::Angular3P);
        (if angular { st.angular_unit } else { st.linear_unit }, angular)
    });
    let (unit, angular) = units.next()?;
    units.all(|u| u == (unit, angular)).then(|| cadcraft_engine::properties::precision_labels(i64::from(unit), angular))
}

/// Properties palette: the selection's common properties, or the current defaults when nothing is selected; formats lengths per drawing units and dispatches setter commands.
pub(crate) fn properties_section(app: &mut CadApp, ui: &mut egui::Ui) {
    // A field keeps unconfirmed text under its id, and handles repeat across drawings: with the
    // drawing (and the block the Block Editor has open in it) in every id, text typed into one
    // drawing's field never reaches another's.
    ui.push_id(drawing_id(app), |ui| {
        properties_header(app, ui);
        let typing = ui.scope_id().with("typing");
        let revision = |app: &CadApp| app.session.state().map_or(0, |st| st.revision);
        // A Craft text field takes Escape before the command line sees it.
        if !craft::ui::runtime::keys::escape_places(ui.ctx()).is_empty()
            && ui.data(|d| d.get_temp::<Typing>(typing).is_some())
            && !crate::framework::overlay_open(app, ui.ctx())
        {
            app.session.cancel();
            ui.data_mut(|d| d.remove::<Typing>(typing));
        }
        let objects = objects_shown(ui, typing, app.session.selection(), revision(app));
        drawing_properties(app, ui, &objects);
        if let Some(field) = ui.data(|d| d.get_temp::<egui::Id>(typing_field())) {
            ui.data_mut(|d| d.insert_temp(typing, Typing { field, objects, revision: revision(app) }));
        }
    });
}

/// Stands for the drawing in front, or the block the Block Editor has open in it: part of the id a window or
/// palette keeps unconfirmed input under.
pub(crate) fn drawing_id(app: &CadApp) -> egui::Id {
    egui::Id::unique(app.session.state().ok().map(|st| (st.uid, st.block_edit.as_ref().map(|be| &be.name))))
}

/// The attributes the block references `sel` have, one row per tag (in any case): the tag, the value they
/// share (`*VARIES*` where they differ or some reference has none), whether any can be edited here, and a
/// hash of every reference's value, which tells a change made since text was typed. One pass over the
/// attributes; a row keeps no value per reference, so the work grows with the attributes, not with their
/// number times the references.
fn several_attribute_summary(d: &cadcraft_doc::Drawing, sel: &[cadcraft_engine::doc::Handle]) -> Vec<(String, String, bool, u64)> {
    use std::hash::{Hash, Hasher};
    #[derive(Default)]
    struct Row {
        tag: String,
        first: Option<String>,
        varies: bool,
        count: usize,
        editable: bool,
        hash: std::hash::DefaultHasher,
    }
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut rows: Vec<Row> = Vec::new();
    for (n, h) in sel.iter().enumerate() {
        // This reference's value per row: attributes sharing a tag show their value when they agree.
        let mut mine: Vec<(usize, String)> = Vec::new();
        for a in cadcraft_engine::attributes(d, *h) {
            let at = *index.entry(a.tag.to_ascii_lowercase()).or_insert_with(|| {
                rows.push(Row { tag: a.tag.clone(), ..Row::default() });
                rows.len() - 1
            });
            rows[at].editable |= a.editable && !a.multiline && !a.value.contains(['\n', '\r']);
            // Every attribute is hashed as it is, before attributes sharing a tag are collapsed to one value:
            // a change to either of two duplicates tells.
            (n, &a.value).hash(&mut rows[at].hash);
            match mine.iter_mut().find(|(i, _)| *i == at) {
                Some((_, v)) if *v != a.value => *v = VARIES.to_string(),
                Some(_) => {}
                None => mine.push((at, a.value)),
            }
        }
        for (at, v) in mine {
            let r = &mut rows[at];
            r.count += 1;
            r.varies |= v == VARIES || r.first.as_ref().is_some_and(|f| *f != v);
            r.first.get_or_insert(v);
        }
    }
    rows.into_iter()
        .map(|r| {
            let shared = r.first.filter(|_| !r.varies && r.count == sel.len());
            (r.tag, shared.unwrap_or_else(|| VARIES.to_string()), r.editable, r.hash.finish())
        })
        .collect()
}

/// The attributes the selected block references have, one row per tag (in any case): the value they
/// share, `*VARIES*` where they differ or some reference has no attribute with the tag. An edit
/// gives the value to every attribute with the tag, in every reference, into `att_set`.
fn several_attribute_rows(
    ui: &mut egui::Ui,
    d: &cadcraft_doc::Drawing,
    sel: &[cadcraft_engine::doc::Handle],
    memo: &SelectionMemo,
    ids: &[String],
    (att_set, stale): (&mut Option<Value>, &mut bool),
    group: &dyn Fn(&mut egui::Ui, &str),
) {
    let rows: Vec<(String, String, bool, u64)> = memo.get("insert.attributes", || several_attribute_summary(d, sel));
    // A tag the references no longer have (ATTSYNC, an undo) takes its pending text with it, and the
    // user is told, as for a removed row of one reference.
    let base = ui.scope_id();
    let tags_id = base.with(("attvals tags", ids));
    let now: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let before = ui.data_mut(|data| data.get_temp::<Vec<String>>(tags_id).unwrap_or_default());
    for tag in before.iter().filter(|t| !now.contains(t)) {
        let id = base.with(("attvals", ids, tag));
        if let Some(p) = ui.data(|data| data.get_temp::<PendingMulti>(id)) {
            *stale |= p.text != p.shown;
            ui.data_mut(|data| data.remove::<PendingMulti>(id));
            ui.memory_mut(|m| m.surrender_focus(id.with("te")));
        }
    }
    ui.data_mut(|data| data.insert_temp(tags_id, now));
    if rows.is_empty() {
        return;
    }
    group(ui, "Attributes");
    for (tag, value, editable, seen) in &rows {
        data_row(ui, tag, |ui| {
            let id = base.with(("attvals", ids, tag));
            if !editable {
                // A row that turned read-only keeps no text typed while it could be edited.
                if let Some(p) = ui.data(|d| d.get_temp::<PendingMulti>(id)) {
                    *stale |= p.text != p.shown;
                    ui.data_mut(|d| d.remove::<PendingMulti>(id));
                    ui.memory_mut(|m| m.surrender_focus(id.with("te")));
                }
                value_box(ui, &value.replace('\n', " "), false, false);
            } else if let Some(v) = several_attr_field(ui, id, tag, value, *seen, stale) {
                *att_set = Some(json!({ "handles": ids, "values": { tag.clone(): v } }));
            }
        });
    }
}

/// The multileader style row, when only multileaders (one or several) are selected: their style,
/// `*VARIES*` where they differ. Returns the `properties.set` call for a style picked (#3276).
fn mleader_style_row(
    ui: &mut egui::Ui,
    d: &cadcraft_doc::Drawing,
    lists: &DrawingChoiceLists,
    sel: &[cadcraft_engine::doc::Handle],
    memo: &SelectionMemo,
) -> Option<Value> {
    let shown = memo.get("mleader.style", || {
        let mut styles = sel.iter().filter_map(|h| d.entity(*h)).map(|e| if let EntityKind::MLeader(m) = &e.kind { Some(&m.style) } else { None });
        let first = styles.next()??;
        let mut same = true;
        for st in styles {
            same &= st? == first;
        }
        Some(if same { first.clone() } else { VARIES.to_string() })
    })?;
    let mut picked = None;
    prop_row(ui, "Multileader style", |ui| {
        picked = pick_menu_entries(ui, "Multileader style", &shown, &lists.mleader_styles);
    });
    picked.map(|n| json!({ "handles": &*memo.ids(), "mleaderStyle": n }))
}

/// The rows under the palette's header, for the objects `sel`.
fn drawing_properties(app: &mut CadApp, ui: &mut egui::Ui, sel: &[cadcraft_engine::doc::Handle]) {
    let t = Tokens::get();
    let Ok(doc_state) = app.session.state() else { return };
    let (doc_uid, doc_rev) = (doc_state.uid, doc_state.revision);
    let uid = Some(doc_uid);
    let d = &doc_state.doc;
    let lists = drawing_choice_lists(ui.ctx(), doc_uid, doc_rev, d);
    ui.add_space(4.0);
    let h = &d.header;
    // Lengths are shown as the drawing's units say (UNITS), and read back in any format.
    let (lu, lp) = (h.i64("LUNITS", 2), h.i64("LUPREC", 4));
    let len = |v: f64| cadcraft_engine::units::format_distance(v, lu, lp);
    let lenx = |v: f64| exact(len(v), v);
    let mut bad: Option<String> = None;
    if sel.is_empty() {
        // Current properties for new objects; each row runs the command that sets it.
        let mut action: Option<(&str, Value)> = None;
        let mut act = |c: &'static str, p: Value| action = Some((c, p));
        // In the Block Editor, the edited block's name and description come first.
        let edited = app.session.state().ok().and_then(|st| {
            let (key, be) = (st.edited_key()?, st.block_edit.as_ref()?);
            let b = d.blocks.get(key).or_else(|| be.host.doc.blocks.get(&be.name));
            Some((key.to_string(), b.map(|b| b.description.clone()).unwrap_or_default()))
        });
        if let Some((name, description)) = edited {
            prop_row(ui, "Name", |ui| {
                value_box(ui, &name, false, false).on_hover_text(crate::tl!("Read-only"));
            });
            prop_row(ui, "Description", |ui| {
                if let Some(text) = edit_field(ui, "Description", ui.scope_id().with("block_description"), description) {
                    act("blocks.description", json!({ "description": text }));
                }
            });
        }
        prop_row(ui, "Color", |ui| {
            let color = h.i64("CECOLOR", 256) as i16;
            let entries = PALETTE_COLORS.map(|(name, index)| Entry::new(index, crate::i18n::t(name).to_owned()));
            let pick = crate::framework::show_palette_select(ui, "properties_color", |ui, epoch| {
                crate::framework::select(crate::tl!("Color"), Bind::given(color), &entries)
                    .id_salt(("properties_color", epoch))
                    .unlisted_label(Color::from_aci(color).name())
                    .size(craft::theme::ControlSize::Sm)
                    .sizing(Sizing::FillWidth)
                    .show(ui)
            });
            if let Some(value) = pick.events.committed() {
                act("color", json!({ "color": value }));
            }
        });
        prop_row(ui, "Layer", |ui| {
            if let Some(l) = pick_menu_entries(ui, "Layer", &h.str("CLAYER", "0"), &lists.layers) {
                act("layer.current", json!({ "name": l }));
            }
        });
        prop_row(ui, "Linetype", |ui| {
            if let Some(l) = pick_menu_entries(ui, "Linetype", &h.str("CELTYPE", "ByLayer"), &lists.linetypes) {
                act("linetype", json!({ "current": l }));
            }
        });
        prop_row(ui, "Linetype scale", |ui| {
            if let Some(f) =
                number(edit_field(ui, "Linetype scale", ui.scope_id().with("cur_celtscale"), format!("{:.4}", h.f64("CELTSCALE", 1.0))), &mut bad)
            {
                act("setvar", json!({ "name": "CELTSCALE", "value": f }));
            }
        });
        prop_row(ui, "Lineweight", |ui| {
            let weight = cadcraft_doc::Lineweight::from_dxf(h.i64("CELWEIGHT", -1) as i16);
            if let Some(value) = lineweight_menu(ui, &weight.name(), &lists.lineweights) {
                act("lweight", json!({"lineweight":value}));
            }
        });
        prop_row(ui, "Transparency", |ui| unavailable(ui, "ByLayer"));
        prop_row(ui, "Thickness", |ui| {
            if let Some(f) = number(edit_field(ui, "Thickness", ui.scope_id().with("cur_thickness"), len(h.f64("THICKNESS", 0.0))), &mut bad) {
                act("setvar", json!({ "name": "THICKNESS", "value": f }));
            }
        });
        prop_row(ui, "Text style", |ui| {
            if let Some(n) = pick_menu_entries(ui, "Text style", &h.str("TEXTSTYLE", "Standard"), &lists.text_styles) {
                act("style.current", json!({ "name": n }));
            }
        });
        prop_row(ui, "Dimension style", |ui| {
            if let Some(n) = pick_menu_entries(ui, "Dimension style", &h.str("DIMSTYLE", "Standard"), &lists.dim_styles) {
                act("dimstyle.current", json!({ "name": n }));
            }
        });
        prop_row(ui, "Multileader style", |ui| {
            if let Some(n) = pick_menu_entries(ui, "Multileader style", &h.str("CMLEADERSTYLE", "Standard"), &lists.mleader_styles) {
                act("mleaderstyle", json!({ "name": n, "current": true }));
            }
        });
        prop_row(ui, "Table style", |ui| {
            if let Some(n) = pick_menu_entries(ui, "Table style", &h.str("CTABLESTYLE", "Standard"), &lists.table_styles) {
                act("tablestyle", json!({ "name": n, "current": true }));
            }
        });
        prop_row(ui, "Annotation scale", |ui| unavailable(ui, "1:1"));
        prop_row(ui, "Text height", |ui| {
            if let Some(f) = number(edit_field(ui, "Text height", ui.scope_id().with("cur_textsize"), len(h.f64("TEXTSIZE", 0.2))), &mut bad) {
                act("setvar", json!({ "name": "TEXTSIZE", "value": f }));
            }
        });
        // The current layout's (or Model's) plot style table; named tables give the current plot style.
        let space = app.session.layout_space();
        let (sheet, current) = space
            .layout()
            .and_then(|n| d.layout(n).map(|l| (n.to_string(), l.page.plot_style_table.clone())))
            .unwrap_or_else(|| ("Model".to_string(), d.model_page.as_ref().map(|m| m.plot_style_table.clone()).unwrap_or_default()));
        let table = cadcraft_doc::plot_style_table(d, &current);
        match table.as_ref().filter(|t| !t.is_color_dependent()) {
            Some(t) => prop_row(ui, "Plot style", |ui| {
                let items = ["ByLayer", "ByBlock"].map(String::from).into_iter().chain(t.styles.iter().map(|s| s.name.clone()));
                if let Some(n) = pick_menu(ui, "Plot style", &h.str("CPLOTSTYLE", "ByLayer"), items) {
                    act("plotstyle", json!({ "name": n }));
                }
            }),
            None => prop_row(ui, "Plot style", |ui| read_only(ui, "ByColor")),
        }
        // New... and Edit... open the Plot Style Manager (after this palette's own command).
        let manager = plot_style_table_row(ui, doc_uid, doc_rev, d, &sheet, &current, &mut act);
        prop_row(ui, "Plot style attached to", |ui| read_only(ui, &sheet));
        let kind = match &table {
            Some(t) if t.is_color_dependent() => "Color-dependent",
            Some(_) => "Named",
            None => "Not available",
        };
        prop_row(ui, "Plot table type", |ui| read_only(ui, kind));
        if let Some((c, p)) = action {
            let _ = app.run(c, p);
        }
        if let Some((table, new_for)) = manager {
            let back = crate::plotstyles::return_dialog(app.ui.dialog.as_deref()).map(str::to_string);
            crate::plotstyles::open_from(app, ui.ctx(), table.as_deref(), new_for, back.as_deref());
        }
        report_bad(app, bad);
        return;
    }
    // Selected objects: common + geometry for a single object.
    let first = sel.first().and_then(|h| d.entity(*h)).map(|e| (**e).clone());
    let Some(e) = first else { return };
    // What the palette works out from the selection is kept while the drawing and the selection
    // stay as they are: with thousands of objects selected, redoing it every frame is slow.
    let memo =
        selection_memo(ui, app, sel, (lu, lp, app.session.angle_settings().shown(0.0).to_bits(), app.session.angle_settings().shown(1.0).to_bits()));
    let same = |key: &'static str, f: &dyn Fn(&cadcraft_doc::Entity) -> String| -> String {
        memo.get(key, || {
            let vals: Vec<String> = sel.iter().filter_map(|h| d.entity(*h)).map(|e| f(e)).collect();
            match vals.first() {
                Some(v0) if vals.iter().all(|v| v == v0) => v0.clone(),
                _ => VARIES.into(),
            }
        })
    };
    let selected_color = memo.get("color", || Some(e.common.color).filter(|c| sel.iter().filter_map(|h| d.entity(*h)).all(|e| e.common.color == *c)));
    let color = selected_color.map_or_else(|| VARIES.into(), Color::name);
    let effective_color = |e: &cadcraft_doc::Entity| {
        let layer = d.layer(&e.common.layer).map_or(Color::WHITE, |l| l.color);
        e.common.color.resolve(layer, Color::WHITE)
    };
    let resolved_color = memo.get("resolved color", || {
        sel.first()
            .and_then(|h| d.entity(*h))
            .map(|e| effective_color(e))
            .filter(|c| sel.iter().filter_map(|h| d.entity(*h)).all(|e| effective_color(e) == *c))
            .unwrap_or(Rgb(255, 255, 255))
    });
    let layer = same("layer", &|e| e.common.layer.clone());
    let linetype = same("linetype", &|e| e.common.linetype.clone());
    let lts = same("ltscale", &|e| format!("{:.4}", e.common.ltscale));
    let lw = same("lineweight", &|e| e.common.lineweight.name());
    let tr = same("transparency", &|e| e.common.transparency.name());
    let link = same("hyperlink", &|e| e.common.hyperlink().map(|l| l.address()).unwrap_or_default());
    // An address can be the marker's own text, so whether the selection differs is kept apart from
    // the text shown.
    let link_varies = memo.get("hyperlink varies", || {
        let mut addresses = sel.iter().filter_map(|h| d.entity(*h)).map(|e| e.common.hyperlink().map(|l| l.address()).unwrap_or_default());
        addresses.next().is_some_and(|first| !addresses.all(|a| a == first))
    });
    let ids = &*memo.ids();
    let mut set: Option<Value> = None;
    let mut custom_set: Option<Value> = None;
    let mut att_set: Option<Value> = None;
    // A Properties attribute field whose pending text was discarded after a change or removal.
    let mut att_stale = false;
    let group = |ui: &mut egui::Ui, title: &str| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        ui.painter().rect_filled(r.shrink2(vec2(6.0, 1.0)), 2.0, t.chrome_dark);
        ui.painter().text(pos2(r.left() + 12.0, r.center().y), egui::Align2::LEFT_CENTER, crate::i18n::t(title), crate::theme::small(), t.text_dim);
    };
    group(ui, "General");
    prop_row(ui, "Color", |ui| {
        let width = (ui.available_width() - 10.0).max(0.0);
        if let Some(c) = crate::layers::color_button_resolved(
            ui,
            ui.scope_id().with(("properties_color", ids)),
            selected_color.unwrap_or(Color::ByLayer),
            resolved_color,
            &color,
            true,
            width,
        ) {
            set = Some(json!({ "handles": ids, "color": c.name() }));
        }
    });
    prop_row(ui, "Layer", |ui| {
        if let Some(value) = pick_menu_entries(ui, "Layer", &layer, &lists.layers) {
            set = Some(json!({"handles":ids,"layer":value}));
        }
    });
    prop_row(ui, "Linetype", |ui| {
        if let Some(value) = pick_menu_entries(ui, "Linetype", &linetype, &lists.linetypes) {
            set = Some(json!({"handles":ids, "linetype":value}));
        }
    });
    prop_row(ui, "Linetype scale", |ui| {
        if let Some(f) = number(edit_field(ui, "Linetype scale", ui.scope_id().with(("lts", ids)), lts.clone()), &mut bad) {
            set = Some(json!({ "handles": ids, "ltscale": f }));
        }
    });
    prop_row(ui, "Lineweight", |ui| {
        if let Some(value) = lineweight_menu(ui, &lw, &lists.lineweights) {
            set = Some(json!({"handles":ids,"lineweight":value}));
        }
    });
    prop_row(ui, "Transparency", |ui| {
        // A click in the percentage field must keep the popover open for typing.
        let opener = Button::new(crate::i18n::t(&tr).to_owned()).size(craft::theme::ControlSize::Sm).show(ui).response;
        let popover = Popover::new(crate::tl!("Transparency"), Bind::kept())
            .id_salt(("transparency", ids))
            .overlay(|overlay| overlay.opened_by(&opener, craft::ui::contract::Trigger::Click))
            .show(ui, |ui, cx| {
                for v in ["ByLayer", "ByBlock"] {
                    if Button::new(crate::i18n::t(v).to_string()).show(ui).clicked() {
                        set = Some(json!({ "handles": ids, "transparency": v }));
                        cx.request_close();
                    }
                }
                crate::dialogs::rule(ui);
                // A fixed percentage, committed when the drag or edit ends.
                let cur = tr.parse::<u8>().ok();
                let pct = SliderField::new(
                    crate::tl!("Percent"),
                    Bind::given(f64::from(cur.unwrap_or(0))).policy(craft::behavior::EditPolicy::OnCommit),
                    0.0..=90.0,
                )
                .id_salt(("prop_tr", ids))
                .step(1.0)
                .unit("%")
                .field_sizing(Sizing::Content)
                .short(true)
                .layout(SliderFieldLayout::Stacked)
                .show(ui);
                if ui.ctx().text_edit_focused() || pct.edit.response.dragged() {
                    note_typing(ui);
                }
                if let Some(&value) = pct.edit.events.committed()
                    && cur != Some(value as u8)
                {
                    set = Some(json!({ "handles": ids, "transparency": value as u8 }));
                }
            });
        crate::framework::return_drawing_focus_after_pointer_popover(ui, &opener, popover.output.closed);
    });
    prop_row(ui, "Hyperlink", |ui| {
        if let Some(address) = edit_field_varying(ui, "Hyperlink", ui.scope_id().with(("hyperlink", ids)), link.clone(), link_varies) {
            set = Some(json!({ "handles": ids, "hyperlink": address }));
        }
    });
    let real = |v: f64| format!("{v:.4}");
    let realx = |v: f64| exact(real(v), v);
    // Rotations show as the drawing measures directions (ANGBASE, ANGDIR).
    let angles = app.session.angle_settings();
    let num = |ui: &mut egui::Ui, label: &str, key: &str, shown: String, set: &mut Option<Value>, bad: &mut Option<String>, ids: &Vec<String>| {
        prop_row(ui, label, |ui| {
            if let Some(f) = number(edit_field(ui, label, ui.scope_id().with((key, ids)), shown), bad) {
                *set = Some(json!({ "handles": ids, key: f }));
            }
        });
    };
    // Text, mtext, dimensions and layout viewports: the rows the engine describes, for one or many of them.
    let desc = described::described(ui, app, sel);
    let mut edit: Option<described::Edit> = None;
    let drawn = desc.as_ref().is_some_and(|desc| described::groups(ui, d, &lists, desc, ids, &mut edit, &mut bad));
    set = mleader_style_row(ui, d, &lists, sel, &memo).or(set);
    if !drawn && sel.len() == 1 {
        group(ui, "Geometry");
        match &e.kind {
            EntityKind::Line(l) => {
                prop_row(ui, "Start X", |ui| {
                    if let Some(f) = number(edit_field(ui, "Start X", ui.scope_id().with(("sx", ids)), len(l.a.x)), &mut bad) {
                        set = Some(json!({ "handles": ids, "start": [f, l.a.y] }));
                    }
                });
                prop_row(ui, "Start Y", |ui| {
                    if let Some(f) = number(edit_field(ui, "Start Y", ui.scope_id().with(("sy", ids)), len(l.a.y)), &mut bad) {
                        set = Some(json!({ "handles": ids, "start": [l.a.x, f] }));
                    }
                });
                prop_row(ui, "End X", |ui| {
                    if let Some(f) = number(edit_field(ui, "End X", ui.scope_id().with(("ex", ids)), len(l.b.x)), &mut bad) {
                        set = Some(json!({ "handles": ids, "end": [f, l.b.y] }));
                    }
                });
                prop_row(ui, "End Y", |ui| {
                    if let Some(f) = number(edit_field(ui, "End Y", ui.scope_id().with(("ey", ids)), len(l.b.y)), &mut bad) {
                        set = Some(json!({ "handles": ids, "end": [l.b.x, f] }));
                    }
                });
                let dlt = l.b.xy() - l.a.xy();
                prop_row(ui, "Delta X", |ui| read_only(ui, &len(dlt.x)));
                prop_row(ui, "Delta Y", |ui| read_only(ui, &len(dlt.y)));
                // Length and angle keep the start point and move the end point.
                num(ui, "Length", "length", len((l.b - l.a).len()), &mut set, &mut bad, ids);
                num(ui, "Angle", "angle", real(dlt.angle().to_degrees()), &mut set, &mut bad, ids);
            }
            EntityKind::Circle(c) => {
                num(ui, "Center X", "cx", len(c.center.x), &mut set, &mut bad, ids);
                num(ui, "Center Y", "cy", len(c.center.y), &mut set, &mut bad, ids);
                num(ui, "Radius", "radius", len(c.radius), &mut set, &mut bad, ids);
                num(ui, "Diameter", "diameter", len(c.radius * 2.0), &mut set, &mut bad, ids);
                num(ui, "Circumference", "circumference", len(c.radius * std::f64::consts::TAU), &mut set, &mut bad, ids);
                num(ui, "Area", "area", real(c.radius * c.radius * std::f64::consts::PI), &mut set, &mut bad, ids);
                if let Some(v) = &mut set
                    && let Some(o) = v.as_object_mut()
                {
                    if let Some(x) = o.remove("cx") {
                        o.insert("center".into(), json!([x, c.center.y]));
                    }
                    if let Some(y) = o.remove("cy") {
                        o.insert("center".into(), json!([c.center.x, y]));
                    }
                }
            }
            EntityKind::Arc(a) => {
                num(ui, "Radius", "radius", len(a.radius), &mut set, &mut bad, ids);
                num(ui, "Start angle", "startAngle", real(a.start.to_degrees()), &mut set, &mut bad, ids);
                num(ui, "End angle", "endAngle", real(a.end.to_degrees()), &mut set, &mut bad, ids);
            }
            // A multileader's text (#1081): it had no field, so it couldn't be changed.
            EntityKind::MLeader(ml) => {
                if let Some(tx) = &ml.text {
                    prop_row(ui, "Contents", |ui| {
                        if let Some(s) = edit_field(ui, "Contents", ui.scope_id().with(("mltxt", &ids)), tx.contents.clone()) {
                            set = Some(json!({ "handles": ids, "text": s }));
                        }
                    });
                    prop_row(ui, "Text style", |ui| {
                        if let Some(n) = pick_menu_entries(ui, "Text style", &tx.style, &lists.text_styles) {
                            set = Some(json!({ "handles": ids, "style": n }));
                        }
                    });
                    num(ui, "Text height", "height", len(tx.height), &mut set, &mut bad, ids);
                }
            }
            EntityKind::LwPolyline(pl) => {
                num(ui, "Global width", "width", len(pl.const_width), &mut set, &mut bad, ids);
                let g = cadcraft_geom::Polyline { vertices: pl.vertices.clone(), closed: pl.closed };
                prop_row(ui, "Length", |ui| read_only(ui, &len(g.len())));
                if pl.closed {
                    prop_row(ui, "Area", |ui| read_only(ui, &format!("{:.4}", g.area().abs())));
                }
                prop_row(ui, "Closed", |ui| {
                    let mut c = pl.closed;
                    let label = if c { "Yes" } else { "No" };
                    if Checkbox::new(Bind::bound(&mut c)).label(crate::i18n::t(label).to_string()).show(ui).response.changed() {
                        set = Some(json!({ "handles": ids, "closed": c }));
                    }
                });
            }
            EntityKind::Polyline3d(pl) => {
                let key = ui.scope_id().with(("poly3d", uid, e.handle));
                polyline3d::rows(ui, pl, key, ids, &len, &mut set, &mut bad);
            }
            EntityKind::Hatch(hh) => {
                prop_row(ui, "Pattern", |ui| {
                    if let Some(name) = patterns::picker(ui, &hh.pattern, d) {
                        set = Some(json!({ "handles": ids, "pattern": name }));
                    }
                });
                num(ui, "Scale", "scale", real(hh.scale), &mut set, &mut bad, ids);
                num(ui, "Angle", "angle", real(hh.angle.to_degrees()), &mut set, &mut bad, ids);
            }
            EntityKind::Insert(i) => {
                // A dynamic block reference shows its dynamic block's name, not its anonymous
                // block's (`*U12`), and its custom properties below.
                let custom = custom_properties(ui, app, e.handle);
                let name = custom.as_ref().map_or_else(|| i.block.clone(), |(n, _)| n.clone());
                prop_row(ui, "Name", |ui| read_only(ui, &name));
                prop_row(ui, "Position X", |ui| read_only(ui, &len(i.insert.x)));
                prop_row(ui, "Position Y", |ui| read_only(ui, &len(i.insert.y)));
                prop_row(ui, "Position Z", |ui| read_only(ui, &len(i.insert.z)));
                num(ui, "Rotation", "rotation", real(angles.shown(i.rotation).to_degrees()), &mut set, &mut bad, ids);
                num(ui, "Scale", "scale", real(i.scale.x), &mut set, &mut bad, ids);
                if let Some((_, props)) = custom.filter(|(_, p)| !p.is_empty()) {
                    group(ui, "Custom");
                    for p in &props {
                        prop_row(ui, &p.name, |ui| {
                            let picked = match (p.editable, p.choices.is_empty()) {
                                (true, false) => {
                                    pick_menu_keyed(ui, ("dynprop", e.handle, p.name.as_str()), &p.name, &p.value, p.choices.iter().cloned())
                                }
                                (true, true) => edit_field(ui, &p.name, ui.scope_id().with(("dynprop", e.handle, &p.name)), p.value.clone()),
                                (false, _) => {
                                    read_only(ui, &p.value);
                                    None
                                }
                            };
                            if let Some(v) = picked.filter(|v| *v != p.value) {
                                custom_set = Some(json!({ "handle": e.handle.hex(), "name": p.name, "value": v }));
                            }
                        });
                    }
                }
                let atts = cadcraft_engine::attributes(d, e.handle);
                // Handles repeat across drawings. Use the same field IDs for display and cleanup.
                let scope = ui.scope_id();
                let field_id = |i| scope.with(("attval", uid, e.handle, i));
                if !atts.is_empty() {
                    group(ui, "Attributes");
                    for (i, a) in atts.iter().enumerate() {
                        data_row(ui, &a.tag, |ui| {
                            // A value with line breaks is edited in the Edit Attributes dialog;
                            // a single-line field would join its lines.
                            if !a.editable || a.value.contains(['\n', '\r']) {
                                // The value cannot be edited here now (it became constant, or it
                                // gained a line break), but text typed while it could still waits
                                // under this place: drop and report it, as `attr_field` does.
                                take_stale_pending(ui, field_id(i), Some(a), &mut att_stale);
                                let r = value_box(ui, &a.value.replace('\n', " "), false, false);
                                r.on_hover_text(if a.editable {
                                    crate::tl!("Multiline: edit it with Edit Attributes")
                                } else {
                                    crate::tl!("Constant")
                                });
                            } else if let Some(v) = attr_field(ui, field_id(i), a, &mut att_stale) {
                                // By place: another attribute may share the tag.
                                att_set = Some(json!({ "handle": e.handle.hex(), "at": { i.to_string(): v } }));
                            }
                        });
                    }
                }
                discard_removed_attr_fields(ui, scope.with(("attcount", uid, e.handle)), field_id, atts.len(), &mut att_stale);
            }
            _ => {}
        }
    } else if !drawn
        && let Some(dims) = sel
            .iter()
            .map(|h| match d.entity(*h).map(|e| &e.kind) {
                Some(EntityKind::Dimension(dm)) => Some(dm),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
    {
        // Several dimensions: every property of one dimension, `*VARIES*` where they differ; an
        // edit applies to all of them.
        group(ui, "Geometry");
        let shared = |key: &'static str, f: &dyn Fn(&cadcraft_doc::Dimension, &cadcraft_doc::DimStyle) -> String| -> String {
            memo.get(key, || {
                let vals: Vec<String> = dims
                    .iter()
                    .map(|dm| {
                        let st = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
                        f(dm, &st)
                    })
                    .collect();
                match vals.first() {
                    Some(v0) if vals.iter().all(|v| v == v0) => shown_part(v0),
                    _ => VARIES.into(),
                }
            })
        };
        let text = shared("dim.text", &|dm, _| dm.text.clone());
        prop_row(ui, "Text override", |ui| {
            if let Some(s) = edit_field(ui, "Text override", ui.scope_id().with(("dimtxt", ids)), text.clone()) {
                set = Some(json!({ "handles": ids, "textOverride": s }));
            }
        });
        let style = shared("dim.style", &|dm, _| dm.style.clone());
        prop_row(ui, "Dim style", |ui| {
            if let Some(n) = pick_menu_entries(ui, "Dim style", &style, &lists.dim_styles) {
                set = Some(json!({ "handles": ids, "dimStyle": n }));
            }
        });
        let numbers = [
            ("Text height", "textHeight", shared("dim.text_height", &|_, st| lenx(st.text_height))),
            ("Arrow size", "arrowSize", shared("dim.arrow_size", &|_, st| lenx(st.arrow_size))),
            ("Dim scale overall", "dimScale", shared("dim.scale", &|_, st| realx(st.scale))),
        ];
        for (label, key, shown) in numbers {
            prop_row(ui, label, |ui| {
                if let Some(f) = number(edit_field(ui, label, ui.scope_id().with((key, ids)), shown), &mut bad) {
                    set = Some(json!({ "handles": ids, key: f }));
                }
            });
        }
        // The precisions as samples in the selected dimensions' unit format (#3691). An angular
        // dimension's text is written with DIMADEC, so its row reads and writes that precision;
        // a selection that mixes angular and linear dimensions keeps the plain decimal labels.
        let angular = dims.iter().all(|dm| matches!(dm.kind, cadcraft_doc::DimKind::Angular | cadcraft_doc::DimKind::Angular3P));
        let labels = selected_precision_labels(d, &dims).unwrap_or_else(|| (0..=8u8).map(|n| n.to_string()).collect());
        let (precision_index, precision) = memo.get("dim.precision", || shared_precision(d, &dims, angular, &labels));
        prop_row(ui, "Precision", |ui| {
            // The picked position, not the first label that matches it: samples repeat.
            let label = if angular { crate::tl!("Angle precision") } else { crate::tl!("Precision") };
            if let Some(n) = pick_menu_index(ui, label, precision_index, &precision, labels.iter().cloned()) {
                let key = if angular { "angularDecimals" } else { "precision" };
                set = Some(json!({ "handles": ids, key: n }));
            }
        });
    } else if !drawn
        && memo
            .get("one type", || sel.iter().filter_map(|h| d.entity(*h)).all(|x| std::mem::discriminant(&x.kind) == std::mem::discriminant(&e.kind)))
    {
        // Several objects of one type: the properties of one object, `*VARIES*` where they differ.
        // Edits apply to all of them; positions are shown but stay read-only, since typing one
        // would move every object to the same place.
        group(ui, "Geometry");
        let shared = |key: &'static str, f: &dyn Fn(&EntityKind) -> Option<String>| -> String {
            memo.get(key, || {
                let vals: Vec<Option<String>> = sel.iter().filter_map(|h| d.entity(*h)).map(|x| f(&x.kind)).collect();
                match vals.first() {
                    Some(Some(v0)) if vals.iter().all(|v| v.as_ref() == Some(v0)) => shown_part(v0),
                    _ => VARIES.into(),
                }
            })
        };
        let deg = |v: f64| real(angles.shown(v).to_degrees());
        let degx = |v: f64| exact(deg(v), angles.shown(v).to_degrees());
        match &e.kind {
            EntityKind::Line(_) => {
                let line = |k: &EntityKind| if let EntityKind::Line(l) = k { Some(l.clone()) } else { None };
                for (label, value) in [
                    ("Start X", shared("line.ax", &|k| line(k).map(|l| lenx(l.a.x)))),
                    ("Start Y", shared("line.ay", &|k| line(k).map(|l| lenx(l.a.y)))),
                    ("End X", shared("line.bx", &|k| line(k).map(|l| lenx(l.b.x)))),
                    ("End Y", shared("line.by", &|k| line(k).map(|l| lenx(l.b.y)))),
                    ("Delta X", shared("line.dx", &|k| line(k).map(|l| lenx(l.b.x - l.a.x)))),
                    ("Delta Y", shared("line.dy", &|k| line(k).map(|l| lenx(l.b.y - l.a.y)))),
                ] {
                    prop_row(ui, label, |ui| read_only(ui, &value));
                }
                num(ui, "Length", "length", shared("line.length", &|k| line(k).map(|l| lenx((l.b - l.a).len()))), &mut set, &mut bad, ids);
                num(
                    ui,
                    "Angle",
                    "angle",
                    shared("line.angle", &|k| line(k).map(|l| realx((l.b.xy() - l.a.xy()).angle().to_degrees()))),
                    &mut set,
                    &mut bad,
                    ids,
                );
            }
            EntityKind::Circle(_) => {
                let circle = |k: &EntityKind| if let EntityKind::Circle(c) = k { Some(c.clone()) } else { None };
                prop_row(ui, "Center X", |ui| read_only(ui, &shared("circle.cx", &|k| circle(k).map(|c| lenx(c.center.x)))));
                prop_row(ui, "Center Y", |ui| read_only(ui, &shared("circle.cy", &|k| circle(k).map(|c| lenx(c.center.y)))));
                num(ui, "Radius", "radius", shared("circle.radius", &|k| circle(k).map(|c| lenx(c.radius))), &mut set, &mut bad, ids);
                num(ui, "Diameter", "diameter", shared("circle.diameter", &|k| circle(k).map(|c| lenx(c.radius * 2.0))), &mut set, &mut bad, ids);
                num(
                    ui,
                    "Circumference",
                    "circumference",
                    shared("circle.circumference", &|k| circle(k).map(|c| lenx(c.radius * std::f64::consts::TAU))),
                    &mut set,
                    &mut bad,
                    ids,
                );
                num(
                    ui,
                    "Area",
                    "area",
                    shared("circle.area", &|k| circle(k).map(|c| realx(c.radius * c.radius * std::f64::consts::PI))),
                    &mut set,
                    &mut bad,
                    ids,
                );
            }
            EntityKind::Arc(_) => {
                let arc = |k: &EntityKind| if let EntityKind::Arc(a) = k { Some(a.clone()) } else { None };
                num(ui, "Radius", "radius", shared("arc.radius", &|k| arc(k).map(|a| lenx(a.radius))), &mut set, &mut bad, ids);
                num(ui, "Start angle", "startAngle", shared("arc.start", &|k| arc(k).map(|a| realx(a.start.to_degrees()))), &mut set, &mut bad, ids);
                num(ui, "End angle", "endAngle", shared("arc.end", &|k| arc(k).map(|a| realx(a.end.to_degrees()))), &mut set, &mut bad, ids);
            }
            EntityKind::Text(_) => {
                let contents = shared("text.value", &|k| if let EntityKind::Text(t) = k { Some(t.value.clone()) } else { None });
                prop_row(ui, "Contents", |ui| {
                    if let Some(s) = edit_field(ui, "Contents", ui.scope_id().with(("txt", ids)), contents.clone()) {
                        set = Some(json!({ "handles": ids, "text": s }));
                    }
                });
                let height = shared("text.height", &|k| if let EntityKind::Text(t) = k { Some(lenx(t.height)) } else { None });
                num(ui, "Height", "height", height, &mut set, &mut bad, ids);
                let rotation = shared("text.rotation", &|k| if let EntityKind::Text(t) = k { Some(degx(t.rotation)) } else { None });
                num(ui, "Rotation", "rotation", rotation, &mut set, &mut bad, ids);
                let width_factor = shared("text.width_factor", &|k| if let EntityKind::Text(t) = k { Some(realx(t.width_factor)) } else { None });
                num(ui, "Width factor", "widthFactor", width_factor, &mut set, &mut bad, ids);
            }
            EntityKind::MText(_) => {
                let contents = shared("mtext.contents", &|k| if let EntityKind::MText(t) = k { Some(t.contents.clone()) } else { None });
                prop_row(ui, "Contents", |ui| {
                    if let Some(s) = edit_field(ui, "Contents", ui.scope_id().with(("mtxt", ids)), contents.clone()) {
                        set = Some(json!({ "handles": ids, "text": s }));
                    }
                });
                let height = shared("mtext.height", &|k| if let EntityKind::MText(t) = k { Some(lenx(t.height)) } else { None });
                num(ui, "Text height", "height", height, &mut set, &mut bad, ids);
                let width = shared("mtext.width", &|k| if let EntityKind::MText(t) = k { Some(lenx(t.width)) } else { None });
                num(ui, "Defined width", "width", width, &mut set, &mut bad, ids);
            }
            EntityKind::LwPolyline(_) => {
                // Only Length and Area need the vertices; the other rows read one field.
                let geom = |p: &cadcraft_doc::LwPolyline| cadcraft_geom::Polyline { vertices: p.vertices.clone(), closed: p.closed };
                let width = shared("poly.width", &|k| if let EntityKind::LwPolyline(p) = k { Some(lenx(p.const_width)) } else { None });
                num(ui, "Global width", "width", width, &mut set, &mut bad, ids);
                let length = shared("poly.length", &|k| if let EntityKind::LwPolyline(p) = k { Some(lenx(geom(p).len())) } else { None });
                prop_row(ui, "Length", |ui| read_only(ui, &length));
                let area = shared("poly.area", &|k| {
                    if let EntityKind::LwPolyline(p) = k { Some(if p.closed { real(geom(p).area().abs()) } else { String::new() }) } else { None }
                });
                prop_row(ui, "Area", |ui| read_only(ui, &area));
                let closed = shared("poly.closed", &|k| {
                    if let EntityKind::LwPolyline(p) = k { Some(if p.closed { "Yes" } else { "No" }.to_string()) } else { None }
                });
                closed_menu(ui, &closed, ids, &mut set);
            }
            EntityKind::Polyline3d(_) => polyline3d::shared_rows(ui, &shared, &lenx, ids, &mut set),
            EntityKind::Hatch(_) => {
                let pattern = shared("hatch.pattern", &|k| if let EntityKind::Hatch(h) = k { Some(h.pattern.clone()) } else { None });
                prop_row(ui, "Pattern", |ui| {
                    if let Some(name) = patterns::picker(ui, &pattern, d) {
                        set = Some(json!({ "handles": ids, "pattern": name }));
                    }
                });
                let scale = shared("hatch.scale", &|k| if let EntityKind::Hatch(h) = k { Some(realx(h.scale)) } else { None });
                num(ui, "Scale", "scale", scale, &mut set, &mut bad, ids);
                let angle = shared("hatch.angle", &|k| if let EntityKind::Hatch(h) = k { Some(realx(h.angle.to_degrees())) } else { None });
                num(ui, "Angle", "angle", angle, &mut set, &mut bad, ids);
            }
            EntityKind::Insert(_) => {
                // A dynamic block reference shows its dynamic block's name, as with one reference;
                // its anonymous blocks (`*U12`) differ from one reference to the next.
                let name = memo.get("insert.name", || {
                    let names: Vec<String> = sel
                        .iter()
                        .filter_map(|h| match d.entity(*h).map(|x| &x.kind) {
                            Some(EntityKind::Insert(i)) => Some(custom_properties(ui, app, *h).map_or_else(|| i.block.clone(), |(n, _)| n)),
                            _ => None,
                        })
                        .collect();
                    match names.first() {
                        Some(n0) if names.iter().all(|n| n == n0) => n0.clone(),
                        _ => VARIES.to_string(),
                    }
                });
                let position = |key: &'static str, f: fn(&cadcraft_doc::Insert) -> f64| {
                    shared(key, &|k| if let EntityKind::Insert(i) = k { Some(len(f(i))) } else { None })
                };
                for (label, value) in [
                    ("Name", name),
                    ("Position X", position("insert.x", |i| i.insert.x)),
                    ("Position Y", position("insert.y", |i| i.insert.y)),
                    ("Position Z", position("insert.z", |i| i.insert.z)),
                ] {
                    prop_row(ui, label, |ui| read_only(ui, &value));
                }
                let rotation = shared("insert.rotation", &|k| if let EntityKind::Insert(i) = k { Some(degx(i.rotation)) } else { None });
                num(ui, "Rotation", "rotation", rotation, &mut set, &mut bad, ids);
                let scale = shared("insert.scale", &|k| if let EntityKind::Insert(i) = k { Some(realx(i.scale.x)) } else { None });
                num(ui, "Scale", "scale", scale, &mut set, &mut bad, ids);
                several_attribute_rows(ui, d, sel, &memo, ids, (&mut att_set, &mut att_stale), &group);
            }
            _ => {}
        }
    }
    if let Some(mut p) = set {
        // A rotation is typed as shown (from ANGBASE, in the ANGDIR sense); properties.set takes it
        // from +X counterclockwise.
        if let Some(r) = p.get_mut("rotation")
            && let Some(v) = r.as_f64()
        {
            *r = json!(app.session.angle_settings().unshown(v.to_radians()).to_degrees());
        }
        let _ = app.run("properties.set", p);
    }
    // A described row the engine couldn't take (a value out of range…) says so.
    if let Some(e) = edit
        && let Ok(r) = app.run("properties.set", e.params)
        && r["ignored"].as_array().is_some_and(|a| !a.is_empty())
    {
        app.session.echo(crate::tf!("{property}: that value can't be used here.", property = crate::i18n::t(e.label)));
    }
    report_bad(app, bad);
    report_stale_attribute(app, att_stale);
    if let Some(p) = custom_set {
        let _ = app.run("blocks.reference.set", p);
    }
    if let Some(p) = att_set {
        run_attedit(app, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use cadcraft_engine::Session;
    use egui::{Color32, Shape};
    use egui_kittest::kittest::Queryable;

    /// English keeps the 35 px halves where they were (right − 120 to right − 50); a longer label
    /// widens its own half, leftwards, so All and My never overlap.
    #[test]
    fn all_my_halves_fit_their_labels() {
        let (all, my) = segment_halves(200.0, 10.0, 14.0, 13.0);
        assert_eq!(all, Rect::from_min_size(pos2(130.0, 10.0), vec2(35.0, 18.0)));
        assert_eq!(my, Rect::from_min_size(pos2(165.0, 10.0), vec2(35.0, 18.0)));
        let (all, my) = segment_halves(200.0, 10.0, 58.0, 30.0);
        assert!(all.width() >= 58.0 + 12.0 && my.width() >= 30.0 + 12.0, "{all:?} {my:?}");
        assert!(all.right() <= my.left() && my.right() == 200.0, "{all:?} {my:?}");
    }

    #[test]
    fn shown_part_takes_off_only_the_number_tag() {
        assert_eq!(shown_part(&exact("5.00".into(), 5.0)), "5.00");
        assert_eq!(shown_part("plain"), "plain");
        assert_eq!(shown_part("a\u{1f}b"), "a\u{1f}b");
        assert_eq!(shown_part(&format!("a{EXACT_SEP}b")), "a\u{1f}b");
    }

    fn contains_swatch(shape: &Shape, color: Color32) -> bool {
        match shape {
            Shape::Rect(r) => r.fill == color && (r.rect.width() - 12.0).abs() < 0.01 && (r.rect.height() - 12.0).abs() < 0.01,
            Shape::Vec(shapes) => shapes.iter().any(|shape| contains_swatch(shape, color)),
            _ => false,
        }
    }

    #[test]
    fn selected_bylayer_entity_paints_its_layer_color_swatch() {
        let mut app = CadApp::new(Session::default(), Services::default());
        app.run("layer.new", json!({ "name": "Blue", "color": 5, "current": true })).unwrap();
        let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        app.run("select", json!({ "handles": [line["handles"][0].clone()] })).unwrap();

        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 1200.0))), ..Default::default() };
        let mut painted_blue = false;
        for _ in 0..2 {
            app.logic(&ctx);
            let mut output = ctx.run_ui(input.clone(), |ui| properties_section(&mut app, ui));
            painted_blue = output.shapes.iter().any(|shape| contains_swatch(&shape.shape, Color32::from_rgb(0, 0, 255)));
            output.textures_delta.clear();
        }
        assert!(painted_blue, "a ByLayer entity on a blue layer needs a blue Properties swatch");
    }

    /// The texts of a painted shape, one string per text.
    fn collect_text(shape: &Shape, out: &mut Vec<String>) {
        match shape {
            Shape::Text(t) => out.push(t.galley.text().to_string()),
            Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_text(s, out)),
            _ => {}
        }
    }

    /// Everything the Properties palette paints for the current selection, one string per text.
    fn painted_texts(app: &mut CadApp, section: fn(&mut CadApp, &mut egui::Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 1200.0))), ..Default::default() };
        let mut texts = Vec::new();
        for _ in 0..2 {
            app.logic(&ctx);
            let mut output = ctx.run_ui(input.clone(), |ui| section(app, ui));
            texts.clear();
            output.shapes.iter().for_each(|s| collect_text(&s.shape, &mut texts));
            output.textures_delta.clear();
        }
        texts
    }

    /// The Door fixture's `code value` lines as DXF pairs.
    fn dxf(src: &str) -> String {
        src.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| {
                let (code, value) = l.split_once(' ').unwrap_or((l, ""));
                format!("{code}\n{value}\n")
            })
            .collect()
    }

    /// An app whose drawing holds two references to the dynamic Door block, each changed so it
    /// points at its own anonymous `*U…` block, as a real dynamic reference does.
    fn app_with_two_door_references() -> CadApp {
        let src = include_str!("../../io/tests/data/dynblock_door.txt").replace("\r\n", "\n");
        let d = cadcraft_io::read_dxf(dxf(&src).as_bytes()).expect("the Door fixture reads");
        let mut s = Session::empty();
        s.open_drawing(d, "door", None);
        let handles: Vec<Value> = [[100.0, 0.0], [100.0, 0.0]]
            .map(|at| s.execute("insert", &json!({ "name": "Door", "at": at })).expect("Door inserts")["handle"].clone())
            .to_vec();
        for h in &handles {
            s.execute("blocks.reference.set", &json!({ "handle": h, "name": "Visibility1", "value": "Closed" })).expect("Visibility1 sets");
        }
        {
            let block = |h: &Value| match &s.doc().unwrap().entity(cadcraft_doc::Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap().kind {
                EntityKind::Insert(i) => i.block.clone(),
                _ => panic!("the handle is not an insert"),
            };
            assert!(handles.iter().all(|h| block(h).starts_with("*U")), "the changed references point at anonymous blocks");
        }
        s.execute("select", &json!({ "handles": handles })).expect("the references select");
        CadApp::new(s, Services::default())
    }

    /// Several references to one dynamic block show its name, not the anonymous `*U…` blocks
    /// they point at; that fix had no regression test.
    #[test]
    fn several_dynamic_block_references_show_the_block_name() {
        let mut app = app_with_two_door_references();
        let texts = painted_texts(&mut app, properties_section);
        assert!(texts.iter().any(|t| t == "Door"), "the dynamic block name shows; painted: {texts:?}");
        assert!(!texts.iter().any(|t| t == VARIES), "both references show the same name; painted: {texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with("*U")), "no anonymous block name shows; painted: {texts:?}");
    }

    /// A dynamic block custom list property named `Layer` must not share an id with General's
    /// `Layer` list: both remain in the accessibility tree and can be changed independently.
    #[test]
    fn dynamic_block_property_named_layer_keeps_general_layer_list() {
        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable, by};

        let src = include_str!("../../io/tests/data/dynblock_door.txt").replace("\r\n", "\n").replace("301 Visibility1", "301 Layer");
        let d = cadcraft_io::read_dxf(dxf(&src).as_bytes()).expect("the Door fixture reads");
        let mut s = Session::empty();
        s.open_drawing(d, "door", None);
        let inserted = s.execute("insert", &json!({ "name": "Door", "at": [0.0, 0.0] })).expect("Door inserts");
        let handle_hex = inserted["handle"].as_str().unwrap().to_string();
        let handle = cadcraft_doc::Handle::parse_hex(&handle_hex).unwrap();
        s.execute("select", &json!({ "handles": [handle_hex] })).expect("Door selects");
        let app = CadApp::new(s, Services::default());

        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
            })
            .with_size(vec2(400.0, 800.0))
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(&ui.ctx().clone());
                    properties_section(app, ui);
                },
                app,
            );
        h.run_steps(4);

        let layer_combos: Vec<Option<String>> = h.query_all_by_role_and_label(Role::ComboBox, "Layer").map(|n| n.accesskit_node().value()).collect();
        assert_eq!(layer_combos.len(), 2, "both General Layer and block property Layer stay in the accessibility tree: {layer_combos:?}");
        assert!(layer_combos.iter().any(|v| v.as_deref() == Some("0")), "General Layer combo present: {layer_combos:?}");
        assert!(layer_combos.iter().any(|v| v.as_deref() == Some("Open")), "block property Layer combo present: {layer_combos:?}");

        // Changing the dynamic block property named Layer updates the block property without touching the entity's layer.
        h.get(by().role(Role::ComboBox).label("Layer").value("Open")).click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::ListBoxOption, "Closed").click();
        h.run_steps(4);

        let doc = h.state().session.doc().unwrap();
        assert_eq!(doc.entity(handle).unwrap().common.layer, "0", "entity layer stays 0");
        let (_, props) = cadcraft_engine::doc::dynblock::custom_properties(doc, handle).expect("custom properties");
        let prop = props.iter().find(|p| p.name == "Layer").expect("Layer custom property");
        assert_eq!(prop.value, "Closed", "dynamic block property Layer updated to Closed");
    }

    /// An attribute tag is the drawing's text: in Spanish `To` is still `To`, not `A`, while the
    /// interface around it is translated.
    #[test]
    fn attribute_tags_in_properties_are_not_translated() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let mut hs = vec![app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone()];
        hs.push(app.run("attdef", json!({ "tag": "To", "default": "T-201", "at": [0, 1] })).unwrap()["handle"].clone());
        app.run("block", json!({ "name": "B", "base": [0, 0], "handles": hs, "keep": "delete" })).unwrap();
        let r = app.run("insert", json!({ "name": "B", "at": [0, 0] })).unwrap();
        let h = cadcraft_engine::doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        // Set here: a file can hold what the commands would not create (a mixed-case tag).
        app.session
            .doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.attribs[0].tag = "To".into();
                    i.attribs[0].text.value = "T-201".into();
                }
            })
            .unwrap();
        app.run("select", json!({ "handles": [r["handle"].clone()] })).unwrap();

        let texts = crate::i18n::with_language("es", || painted_texts(&mut app, properties_section));
        assert!(texts.iter().any(|t| t == "Rotación"), "the interface is translated; painted: {texts:?}");
        assert!(texts.iter().any(|t| t == "To"), "the tag is shown as it is; painted: {texts:?}");
        assert!(!texts.iter().any(|t| t == "A"), "the tag is not translated; painted: {texts:?}");
    }

    /// Several block references selected: one attributes row per tag, showing the value they share
    /// or `*VARIES*`; an edit by tag, in any case, reaches every reference.
    #[test]
    fn several_block_references_show_one_attribute_row_per_tag() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let mut hs = vec![app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone()];
        for (tag, default) in [("SHARED", "same"), ("DIFFERS", "one")] {
            hs.push(app.run("attdef", json!({ "tag": tag, "default": default, "at": [0, 1] })).unwrap()["handle"].clone());
        }
        app.run("block", json!({ "name": "B", "base": [0, 0], "handles": hs, "keep": "delete" })).unwrap();
        let a = app.run("insert", json!({ "name": "B", "at": [0, 0] })).unwrap()["handle"].clone();
        let b = app.run("insert", json!({ "name": "B", "at": [50, 0], "attribs": { "DIFFERS": "two" } })).unwrap()["handle"].clone();
        app.run("select", json!({ "handles": [a.clone(), b.clone()] })).unwrap();

        // The value is painted after its label.
        let after = |texts: &[String], label: &str| texts.iter().position(|t| t == label).and_then(|i| texts.get(i + 1)).cloned();
        let texts = painted_texts(&mut app, properties_section);
        assert!(texts.iter().any(|t| t == "Attributes"), "painted: {texts:?}");
        assert_eq!(after(&texts, "DIFFERS").as_deref(), Some(VARIES), "painted: {texts:?}");
        assert_eq!(after(&texts, "SHARED").as_deref(), Some("same"), "painted: {texts:?}");

        // Giving the tag one value to both references makes the row show it.
        app.run("attedit", json!({ "handles": [a, b], "values": { "differs": "both" } })).unwrap();
        let texts = painted_texts(&mut app, properties_section);
        assert_eq!(after(&texts, "DIFFERS").as_deref(), Some("both"), "painted: {texts:?}");
    }

    /// Several dimensions selected: the Properties palette shows all of a dimension's properties,
    /// `*VARIES*` for those that differ, and an edit applies to every dimension.
    #[test]
    fn several_dimensions_show_every_property_with_varies_for_different_ones() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let first = app.run("dimlinear", json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap()["handle"].as_str().unwrap().to_string();
        let second =
            app.run("dimlinear", json!({ "p1": [0, 0], "p2": [20, 0], "at": [5, 6], "text": "X" })).unwrap()["handle"].as_str().unwrap().to_string();
        app.run("select", json!({ "handles": [first, second] })).unwrap();

        let texts = painted_texts(&mut app, properties_section);
        for want in ["Text override", "Dim style", "Text height", "Arrow size", "Dim scale overall", "Precision"] {
            assert!(texts.iter().any(|t| t.as_str() == crate::i18n::t(want)), "the palette shows `{want}`; painted: {texts:?}");
        }
        assert!(texts.iter().any(|t| t == VARIES), "the differing text override shows {VARIES}; painted: {texts:?}");

        app.run("properties.set", json!({ "handles": [first, second], "textHeight": 7 })).unwrap();
        let texts = painted_texts(&mut app, properties_section);
        assert!(texts.iter().any(|t| t == "7.0000" || t == "7"), "the common text height is shown; painted: {texts:?}");
    }

    #[test]
    fn different_dms_precisions_vary_even_when_the_samples_match() {
        let mut app = CadApp::new(Session::default(), Services::default());
        app.run("dimstyle", json!({ "name": "Standard", "DIMAUNIT": 1, "DIMADEC": 3 })).unwrap();
        let handles =
            [10, 20].map(|x| app.run("dimangular", json!({ "vertex": [0, 0], "p1": [x, 0], "p2": [0, x], "at": [5, 5] })).unwrap()["handle"].clone());
        let sample = |app: &CadApp| {
            let d = app.session.doc().unwrap();
            let dims: Vec<_> = d.model.iter().filter_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).collect();
            assert_eq!(dims.len(), 2);
            let labels = selected_precision_labels(d, &dims).unwrap();
            assert_eq!(labels[3], labels[4], "DMS precisions 3 and 4 share a sample");
            (shared_precision_sample(d, &dims, true, &labels), labels[3].clone())
        };
        let (shown, label) = sample(&app);
        assert_eq!(shown, label, "two dimensions at precision 3 show their common sample");

        app.run("properties.set", json!({ "handles": [&handles[1]], "angularDecimals": 4 })).unwrap();
        let (shown, _) = sample(&app);
        assert_eq!(shown, VARIES, "precisions 3 and 4 differ despite the identical samples");
    }

    /// Values the display rounds alike still count as different: two dimensions whose text heights
    /// differ by a millionth show `*VARIES*`, as do two circles whose radii do. Float noise (a
    /// ten-trillionth) is not a difference.
    #[test]
    fn round_off_next_to_zero_is_no_difference() {
        let tag = |v: f64| super::exact("0.0000".into(), v);
        assert_eq!(tag(0.0), tag(1.2e-16));
        assert_eq!(tag(0.0), tag(-3e-15));
        assert_ne!(tag(0.0), tag(1e-6), "a real difference below the display precision still shows");
    }

    #[test]
    fn values_that_differ_below_the_display_precision_still_vary() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let dims: Vec<String> = [10, 20]
            .map(|x| app.run("dimlinear", json!({ "p1": [0, 0], "p2": [x, 0], "at": [5, 3] })).unwrap()["handle"].as_str().unwrap().to_string())
            .to_vec();
        app.run("select", json!({ "handles": dims.clone() })).unwrap();
        app.run("properties.set", json!({ "handles": [dims[0].clone()], "textHeight": 7.0 })).unwrap();
        app.run("properties.set", json!({ "handles": [dims[1].clone()], "textHeight": 7.0 + 1e-13 })).unwrap();
        // The row's value is painted after its label (the measurements and text positions of the
        // two dimensions do differ).
        let text_height = |texts: &[String]| texts.iter().position(|t| t == "Text height").and_then(|i| texts.get(i + 1)).cloned();
        let texts = painted_texts(&mut app, properties_section);
        assert_ne!(text_height(&texts).as_deref(), Some(VARIES), "noise below 12 digits is not a difference; painted: {texts:?}");
        app.run("properties.set", json!({ "handles": [dims[1].clone()], "textHeight": 7.000001 })).unwrap();
        let texts = painted_texts(&mut app, properties_section);
        assert_eq!(text_height(&texts).as_deref(), Some(VARIES), "7 and 7.000001 differ although both show as 7.0000; painted: {texts:?}");

        let mut app = CadApp::new(Session::default(), Services::default());
        let circles = circles(&mut app, &[2, 2], json!({}));
        app.run("select", json!({ "handles": circles.clone() })).unwrap();
        app.run("properties.set", json!({ "handles": [circles[1].clone()], "radius": 2.000001 })).unwrap();
        let h = palette(app);
        assert!(h.query_all_by_value(VARIES).count() > 0, "radii 2 and 2.000001 vary");
    }

    /// The palette, for one line and for several, and Quick Properties show a sloped line's 3D
    /// length, as LIST does (#4505).
    #[test]
    fn a_sloped_line_shows_its_3d_length() {
        use cadcraft_doc::{EntityKind, Line};
        use cadcraft_geom::Vec3;
        let mut app = CadApp::new(Session::default(), Services::default());
        // 5 long each, 3 of it in plan.
        let handles = [0.0, 9.0]
            .map(|y| app.session.add_entity(EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(3.0, y, 4.0) })).unwrap().hex());
        let quick: fn(&mut CadApp, &mut egui::Ui) = |app, ui| {
            app.session.settings.qpmode = true;
            crate::quick::quick_properties(app, &ui.ctx().clone());
        };
        for (name, section, shown) in [
            ("one", properties_section as fn(&mut CadApp, &mut egui::Ui), &handles[..1]),
            ("several", properties_section, &handles[..]),
            ("quick", quick, &handles[..1]),
        ] {
            app.run("select", json!({ "handles": shown })).unwrap();
            let texts = painted_texts(&mut app, section);
            let length = texts.iter().position(|t| t == "Length").and_then(|i| texts.get(i + 1));
            assert_eq!(length.map(String::as_str), Some("5.0000"), "{name}; painted: {texts:?}");
        }
    }

    /// Two objects of each type, selected together: the palette shows the type's properties (not
    /// just General), `*VARIES*` for the ones that differ, and an edit reaches both objects.
    #[test]
    fn several_objects_of_one_type_show_their_properties_with_varies() {
        let cases: [(&str, [Value; 2], &[&str]); 6] = [
            ("line", [json!({ "points": [[0, 0], [10, 0]] }), json!({ "points": [[0, 5], [20, 5]] })], &["Start X", "Length", "Angle"]),
            ("circle", [json!({ "center": [0, 0], "radius": 2 }), json!({ "center": [9, 9], "radius": 5 })], &["Center X", "Radius", "Area"]),
            (
                "text",
                [json!({ "at": [0, 0], "text": "A", "height": 2 }), json!({ "at": [0, 9], "text": "B", "height": 3 })],
                &["Contents", "Height", "Rotation"],
            ),
            (
                "pline",
                [json!({ "vertices": [[0, 0], [4, 0], [4, 4]] }), json!({ "vertices": [[0, 9], [8, 9], [8, 12]] })],
                &["Global width", "Length", "Closed"],
            ),
            (
                "arc",
                [json!({ "center": [0, 0], "radius": 3, "start": 0, "end": 90 }), json!({ "center": [9, 0], "radius": 6, "start": 10, "end": 80 })],
                &["Radius", "Start angle", "End angle"],
            ),
            (
                "mtext",
                [json!({ "at": [0, 0], "text": "A", "height": 2 }), json!({ "at": [0, 9], "text": "B", "height": 3 })],
                &["Contents", "Text height", "Defined width"],
            ),
        ];
        for (command, params, labels) in cases {
            let mut app = CadApp::new(Session::default(), Services::default());
            let handles: Vec<String> = params
                .iter()
                .map(|p| {
                    let out = app.run(command, p.clone()).unwrap();
                    out["handle"].as_str().map_or_else(|| out["handles"][0].as_str().unwrap().to_string(), str::to_string)
                })
                .collect();
            app.run("select", json!({ "handles": handles })).unwrap();
            let texts = painted_texts(&mut app, properties_section);
            for want in labels {
                assert!(texts.iter().any(|t| t.as_str() == crate::i18n::t(want)), "{command}: the palette shows `{want}`; painted: {texts:?}");
            }
            assert!(texts.iter().any(|t| t == VARIES), "{command}: differing values show {VARIES}; painted: {texts:?}");
        }
    }

    /// The radius of every selected circle.
    fn selected_radii(app: &CadApp) -> Vec<f64> {
        let d = app.session.doc().unwrap();
        app.session
            .selection()
            .iter()
            .filter_map(|h| d.entity(*h))
            .filter_map(|e| if let EntityKind::Circle(c) = &e.kind { Some(c.radius) } else { None })
            .collect()
    }

    /// The radius of each circle in `handles`, selected or not.
    fn radii_of(app: &CadApp, handles: &[String]) -> Vec<f64> {
        let d = app.session.doc().unwrap();
        handles
            .iter()
            .filter_map(|h| d.entity(cadcraft_doc::Handle::parse_hex(h)?))
            .filter_map(|e| if let EntityKind::Circle(c) = &e.kind { Some(c.radius) } else { None })
            .collect()
    }

    /// A palette showing `app`'s selection, a few frames in.
    fn palette(app: CadApp) -> egui_kittest::Harness<'static, CadApp> {
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(vec2(400.0, 1200.0))
            .build_ui_state(|ui, app: &mut CadApp| properties_section(app, ui), app);
        h.run_steps(3);
        h
    }

    /// Types `text` into the first `*VARIES*` field (the Radius, whose row comes first) and commits it.
    fn type_into_first_varies(h: &mut egui_kittest::Harness<'static, CadApp>, text: &str) {
        type_into_varies(h, "Radius", text);
    }

    /// Types `text` into the `*VARIES*` field labelled `label` and commits it.
    fn type_into_varies(h: &mut egui_kittest::Harness<'static, CadApp>, label: &'static str, text: &str) {
        let radius =
            || egui_kittest::kittest::by().role(egui::accesskit::Role::TextInput).label(label).value(VARIES).predicate(|node| !node.is_hidden());
        h.get(radius()).focus();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(2);
        h.get(radius()).type_text(text);
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
    }

    fn circles(app: &mut CadApp, radii: &[i32], extra: Value) -> Vec<String> {
        radii
            .iter()
            .map(|r| {
                let mut p = json!({ "center": [0, 0], "radius": r });
                if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
                    o.extend(e.clone());
                }
                app.run("circle", p).unwrap()["handle"].as_str().unwrap().to_string()
            })
            .collect()
    }

    /// #3573: a click on the Transparency menu's percentage box leaves the menu open and lets a
    /// value be typed into it.
    #[test]
    fn a_transparency_percentage_can_be_typed() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let handle = line["handles"][0].as_str().unwrap().to_string();
        app.run("select", json!({ "handles": [handle.clone()] })).unwrap();
        let mut h = palette(app);
        // The menu button shows its value (ByLayer, as other rows do); take the one on the
        // Transparency row.
        let row = h.get_by_role_and_label(egui::accesskit::Role::Label, "Transparency").rect();
        h.query_all_by_label("ByLayer").find(|n| n.rect().center().y > row.top() && n.rect().center().y < row.bottom()).unwrap().click();
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Percent").click();
        h.run_steps(3);
        let field = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Percent");
        assert!(field.is_focused(), "the click leaves the menu open, with the percentage box focused");
        field.type_text("50");
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        let h0 = cadcraft_engine::doc::Handle::parse_hex(&handle).unwrap();
        let shown = h.state().session.doc().unwrap().entity(h0).map(|e| e.common.transparency);
        assert_eq!(shown, Some(cadcraft_engine::doc::Transparency::Percent(50)), "the typed percentage reaches the line");
    }

    /// A value typed into the palette goes to every selected object, not just the first.
    #[test]
    fn typing_a_shared_value_changes_every_selected_object() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let handles = circles(&mut app, &[2, 5, 9], json!({}));
        app.run("select", json!({ "handles": handles })).unwrap();
        let mut h = palette(app);
        type_into_first_varies(&mut h, "7");
        assert_eq!(selected_radii(h.state()), vec![7.0, 7.0, 7.0], "all three circles take the typed radius");
    }

    /// Objects with different addresses show the marker in the Hyperlink row; typing the marker's own
    /// text there is an address like any other and reaches every object, while a field left
    /// untouched changes nothing.
    #[test]
    fn the_marker_text_can_be_typed_as_an_address_over_differing_links() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let handles = circles(&mut app, &[4, 4], json!({}));
        for (handle, address) in handles.iter().zip(["a.html", "b.html"]) {
            app.run("properties.set", json!({ "handles": [handle], "hyperlink": address })).unwrap();
        }
        app.run("select", json!({ "handles": handles.clone() })).unwrap();
        let address = |h: &egui_kittest::Harness<'static, CadApp>, handle: &str| {
            let h0 = cadcraft_engine::doc::Handle::parse_hex(handle).unwrap();
            h.state().session.doc().unwrap().entity(h0).and_then(|e| e.common.hyperlink().map(|l| l.address()))
        };
        let mut h = palette(app);
        h.get(
            egui_kittest::kittest::by().role(egui::accesskit::Role::TextInput).label("Hyperlink").value(VARIES).predicate(|node| !node.is_hidden()),
        )
        .focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(address(&h, &handles[0]).as_deref(), Some("a.html"), "an untouched field keeps each object's own address");
        assert_eq!(address(&h, &handles[1]).as_deref(), Some("b.html"));
        type_into_varies(&mut h, "Hyperlink", VARIES);
        assert_eq!(address(&h, &handles[0]).as_deref(), Some(VARIES), "the marker text typed in is the address");
        assert_eq!(address(&h, &handles[1]).as_deref(), Some(VARIES));
    }

    /// The edit to several objects is one undo step.
    #[test]
    fn editing_several_objects_is_one_undo_step() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let handles = circles(&mut app, &[2, 5, 9], json!({}));
        app.run("select", json!({ "handles": handles.clone() })).unwrap();
        let mut h = palette(app);
        type_into_first_varies(&mut h, "7");
        assert_eq!(radii_of(h.state(), &handles), vec![7.0, 7.0, 7.0], "the edit reached all three");
        h.state_mut().run("undo", json!({})).unwrap();
        assert_eq!(radii_of(h.state(), &handles), vec![2.0, 5.0, 9.0], "one undo puts back all three radii");
    }

    /// A mixed selection has no type to show: only the properties every object has (General), so
    /// no Radius row, however different the circles' radii are. One object is unchanged: its own
    /// values, nothing varies.
    #[test]
    fn mixed_types_show_general_only_and_one_object_is_unchanged() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let mut handles = circles(&mut app, &[2, 5], json!({}));
        let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
        let circles_only = handles.clone();
        handles.push(line);
        app.run("select", json!({ "handles": handles })).unwrap();
        let mut h = palette(app);
        assert_eq!(h.query_all_by_value(VARIES).count(), 0, "two circles and a line show no Radius to vary");
        h.state_mut().run("select", json!({ "handles": circles_only.clone() })).unwrap();
        h.run_steps(3);
        assert!(h.query_all_by_value(VARIES).count() > 0, "the two circles alone do show it");
        h.state_mut().run("select", json!({ "handles": [circles_only[0].clone()] })).unwrap();
        h.run_steps(3);
        assert_eq!(h.query_all_by_value(VARIES).count(), 0, "one circle shows its own radius");
        assert!(h.query_all_by_value("2.0000").count() > 0);
    }

    /// The values the palette works out are kept for a drawing revision and a selection, and
    /// worked out again when either changes.
    #[test]
    fn shared_values_follow_the_drawing_and_the_selection() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let handles: Vec<String> =
            [2, 5].map(|r| app.run("circle", json!({ "center": [0, 0], "radius": r })).unwrap()["handle"].as_str().unwrap().to_string()).to_vec();
        app.run("select", json!({ "handles": handles.clone() })).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(vec2(400.0, 1200.0))
            .build_ui_state(|ui, app: &mut CadApp| properties_section(app, ui), app);
        h.run_steps(3);
        assert!(h.query_all_by_value(VARIES).count() > 0, "two different radii show {VARIES}");
        h.state_mut().run("properties.set", json!({ "handles": handles, "radius": 4.0 })).unwrap();
        h.run_steps(3);
        assert!(h.query_all_by_value(VARIES).count() == 0, "after both radii are 4 nothing varies");
        h.state_mut().run("select", json!({ "handles": [handles[0].clone()] })).unwrap();
        h.run_steps(3);
        assert!(h.query_all_by_value("4.0000").count() > 0, "one circle alone shows its radius");
    }

    /// The header's object types are kept from frame to frame, and worked out again when the
    /// drawing or the selection changes (#1073).
    #[test]
    fn the_selected_object_types_are_worked_out_once_per_selection() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let mut circle = |r: f64| app.run("circle", json!({ "center": [0, 0], "radius": r })).unwrap()["handle"].as_str().unwrap().to_string();
        let circles = [circle(2.0), circle(5.0)];
        app.run("line", json!({ "points": [[0, 0], [9, 0]] })).unwrap();
        app.run("selectall", json!({})).unwrap();
        let sel = app.session.selection();
        let line = sel.iter().map(|h| h.hex()).find(|h| !circles.contains(h)).unwrap();
        let ctx = egui::Context::default();
        let frame = |app: &CadApp, sel: &[cadcraft_engine::doc::Handle]| {
            let mut types = None;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| types = selected_types(ui, app, sel));
            output.textures_delta.clear();
            types.expect("a drawing is open")
        };
        let of = |types: &SelectedTypes, ty: &str| -> Vec<String> {
            types.0.iter().filter(|(t, _)| *t == ty).flat_map(|(_, hs)| hs.iter().map(|h| h.hex())).collect()
        };
        let first = frame(&app, &sel);
        assert_eq!((of(&first, "Circle"), of(&first, "Line")), (circles.to_vec(), vec![line.clone()]));
        assert!(std::sync::Arc::ptr_eq(&first, &frame(&app, &sel)), "nothing changed, so nothing is looked up again");
        let fewer: Vec<_> = sel.iter().copied().filter(|h| h.hex() != circles[0]).collect();
        let other = frame(&app, &fewer);
        assert_eq!((of(&other, "Circle"), of(&other, "Line")), (vec![circles[1].clone()], vec![line.clone()]), "another selection");
        app.run("erase", json!({ "handles": [line] })).unwrap();
        let edited = frame(&app, &fewer);
        assert_eq!((of(&edited, "Circle"), of(&edited, "Line")), (vec![circles[1].clone()], Vec::new()), "the same selection after an edit");
    }

    /// The painted texts with their top edge, in paint order.
    fn painted_texts_at(shape: &Shape, out: &mut Vec<(String, f32)>) {
        match shape {
            Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos.y)),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| painted_texts_at(shape, out)),
            _ => {}
        }
    }

    #[test]
    fn the_layer_list_is_sorted_by_name_not_by_creation_order() {
        // #2858: layers made out of order (Z, a, M) show A to Z, ignoring case, as in the Layer
        // Properties Manager.
        let mut app = CadApp::new(Session::default(), Services::default());
        for name in ["Z_Finish", "a_Base", "M_Layout"] {
            app.run("layer.new", json!({ "name": name })).unwrap();
        }
        app.ui.show_layer_list = true;
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 1200.0))), ..Default::default() };
        let mut texts = Vec::new();
        for _ in 0..2 {
            app.logic(&ctx);
            let mut output = ctx.run_ui(input.clone(), |ui| layers_section(&mut app, ui));
            texts.clear();
            output.shapes.iter().for_each(|shape| painted_texts_at(&shape.shape, &mut texts));
            output.textures_delta.clear();
        }
        let names = ["0", "a_Base", "M_Layout", "Z_Finish"];
        let mut rows: Vec<(String, f32)> = texts.into_iter().filter(|(t, _)| names.contains(&t.as_str())).collect();
        rows.sort_by(|a, b| a.1.total_cmp(&b.1));
        // The current layer's name is painted first, in the combo above the list; the list follows.
        assert_eq!(rows.remove(0).0, "0", "the combo above the list shows the current layer");
        let order: Vec<&str> = rows.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(order, names, "the list runs from top to bottom by name");
    }

    #[test]
    fn toolsets_gear_exposes_translated_options_name() {
        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;

        const TEMPLATE: &str = "{name} options";
        const GERMAN_TEMPLATE: &str = "{name}-Optionen";
        crate::i18n::with_test_translation("de", TEMPLATE, GERMAN_TEMPLATE, || {
            let mut app = CadApp::new(Session::default(), Services::default());
            app.ui.in_window_menu = false;
            app.integrated_titlebar = true;
            app.ui.interface_language = crate::i18n::Preference::German;
            let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(1280.0, 760.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(&ui.ctx().clone());
                    app.ui(ui);
                },
                app,
            );
            h.run_steps(5);

            let draw_de = crate::i18n::tr("de", "Draw");
            assert_ne!(draw_de, "Draw");
            let expected = format!("{draw_de}-Optionen");
            assert!(h.query_by_role_and_label(Role::Button, &expected).is_some(), "gear button is named {expected:?}");
            assert!(h.query_by_role_and_label(Role::Button, "Draw options").is_none(), "gear button must not stay untranslated English");
            h.get_by_role_and_label(Role::Button, &expected).click();
            h.run_steps(5);
            assert!(h.query_by_role_and_label(Role::Dialog, &expected).is_some(), "gear popover is named {expected:?}");
            assert!(h.query_by_role_and_label(Role::Dialog, "Draw options").is_none(), "gear popover must not stay untranslated English");
        });
    }
}
