use super::display::MAX_TRANSPARENCY;
use super::{Color, Ctx, Drawing, Entity, Ink, Lineweight, ink};

/// An object's colour, lineweight (mm), linetype, linetype scale, visibility, the transparency
/// of the layer it is drawn on (for ByLayer, see [`transparency`]) and its locked-layer fade.
type Resolved = (Ink, f32, Option<cadcraft_doc::Linetype>, f64, bool, u8, u8);

/// The layer AutoCAD keeps its dynamic dimensional constraints on (DIMENSION objects whose text
/// is `name=expression`). They "do not display when the drawing is plotted":
/// <https://help.autodesk.com/cloudhelp/2015/ENU/AutoCAD-LT/files/GUID-F7ED2587-8F25-4770-BD13-C7C95456E707.htm>.
/// The help doesn't name the layer. The name is in
/// <https://forum.aspose.com/t/missing-layer-in-the-pdf-rendering-file/272362> and in Autodesk's
/// sample drawings `architectural_example-imperial.dwg`, `civil_example-imperial.dwg` and
/// `mechanical_example-imperial.dwg`.
pub(crate) const DYNAMIC_CONSTRAINT_LAYER: &str = "*LayerNameForDynamicConstraint";

pub(crate) fn resolve(ctx: &Ctx, e: &Entity, plotting: bool) -> Resolved {
    // A selection through a viewport counts a point on Defpoints inside a block whatever the
    // viewport freezes.
    let kept = ctx.selecting && ctx.depth > 0 && cadcraft_doc::point_on_defpoints(e);
    resolve_in(ctx, &e.common, plotting, if kept { &[] } else { ctx.frozen })
}

/// Whether `e` is drawn at all in `ctx` (its own visibility, its layer being on, thawed and, when
/// plotting, plottable, and the viewport not freezing it): what [`resolve`] reports as visible,
/// without working out the rest of its properties.
pub(crate) fn is_shown(ctx: &Ctx, e: &Entity, plotting: bool) -> bool {
    let kept = ctx.selecting && ctx.depth > 0 && cadcraft_doc::point_on_defpoints(e);
    let name = effective_layer(ctx, &e.common);
    shown_in(&e.common, ctx.d.layer(name), name, plotting, if kept { &[] } else { ctx.frozen })
}

fn shown_in(c: &cadcraft_doc::Common, layer: Option<&cadcraft_doc::Layer>, layer_name: &str, plotting: bool, frozen: &[String]) -> bool {
    c.visible
        && layer.is_none_or(|l| l.visible() && (!plotting || l.plot))
        && !frozen.iter().any(|f| f.eq_ignore_ascii_case(layer_name))
        && !(plotting && layer_name.eq_ignore_ascii_case(DYNAMIC_CONSTRAINT_LAYER))
}

/// The layer an object with properties `c` is drawn on: layer "0" inside a block takes the block
/// reference's layer.
fn effective_layer<'a>(ctx: &'a Ctx, c: &'a cadcraft_doc::Common) -> &'a str {
    layer_drawn_on(ctx, &c.layer)
}

/// [`effective_layer`] for an object on layer `layer`.
pub(crate) fn layer_drawn_on<'a>(ctx: &'a Ctx, layer: &'a str) -> &'a str {
    if layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { layer }
}

/// Whether a block reference that [`resolve`] finds hidden still shows the objects of its block
/// that are on layers of their own: it is hidden only because its layer is off (or not plotted,
/// when plotting). As in AutoCAD, the objects on layer 0 take the reference's layer and stay
/// hidden, the others (attributes too) are drawn when their own layer is on. A frozen layer (also
/// frozen in the viewport) or an invisible reference hides everything.
pub(crate) fn contents_outlive_layer(ctx: &Ctx, e: &Entity) -> bool {
    let c = &e.common;
    let layer_name = effective_layer(ctx, c);
    c.visible && !ctx.d.layer(layer_name).is_some_and(|l| l.frozen) && !ctx.frozen.iter().any(|f| f.eq_ignore_ascii_case(layer_name))
}

/// [`resolve`] for an object's properties `c`.
pub(crate) fn resolve_common(ctx: &Ctx, c: &cadcraft_doc::Common, plotting: bool) -> Resolved {
    resolve_in(ctx, c, plotting, ctx.frozen)
}

/// [`resolve_common`] with `frozen` as the layers the viewport leaves out.
fn resolve_in(ctx: &Ctx, c: &cadcraft_doc::Common, plotting: bool, frozen: &[String]) -> Resolved {
    let d = ctx.d;
    let layer_name = effective_layer(ctx, c);
    let layer = d.layer(layer_name);
    let visible = shown_in(c, layer, layer_name, plotting, frozen);
    let layer_color = ctx.layer_color(layer_name).unwrap_or(Color::Index(7));
    let rgb = ink(c.color, layer_color, ctx.block_color);
    let lw = match c.lineweight {
        Lineweight::ByLayer => layer.map(|l| l.lineweight).unwrap_or(Lineweight::Default),
        Lineweight::ByBlock => ctx.block_lw,
        x => x,
    };
    let lw_mm = match lw {
        Lineweight::Mm100(v) => f32::from(v) / 100.0,
        _ => default_lineweight(d),
    };
    // Without copying the names: this runs for every object drawn.
    let lt_name: &str = if c.linetype.eq_ignore_ascii_case("bylayer") {
        layer.map_or("Continuous", |l| l.linetype.as_str())
    } else if c.linetype.eq_ignore_ascii_case("byblock") {
        ctx.block_ltype.as_str()
    } else {
        c.linetype.as_str()
    };
    let lt = d.linetype(lt_name).filter(|l| !l.pattern.is_empty()).cloned();
    let scale = d.header.f64("LTSCALE", 1.0) * c.ltscale * ctx.lt_factor;
    (rgb, lw_mm, lt, scale, visible, layer.map_or(0, |l| l.transparency), lock_fade(d, layer, plotting))
}

/// The fade (percent, 0..=90) of an object on `layer`: LAYLOCKFADECTL when the layer is locked
/// (0 or negative: no fade); plots never fade. Only [`Options::on_screen`] builds apply it.
fn lock_fade(d: &Drawing, layer: Option<&cadcraft_doc::Layer>, plotting: bool) -> u8 {
    if plotting || !layer.is_some_and(|l| l.locked) {
        return 0;
    }
    d.header.i64("LAYLOCKFADECTL", 50).clamp(0, i64::from(MAX_TRANSPARENCY)) as u8
}

/// The transparency (percent, 0..=90) of an object whose own setting is `t`: the percentage, its
/// layer's `layer` when ByLayer (layer 0 inside a block: the block reference's layer, as
/// [`resolve_common`] finds it), the block reference's `block` when ByBlock (opaque outside
/// blocks).
pub(crate) fn transparency(t: cadcraft_doc::Transparency, layer: u8, block: u8) -> u8 {
    let t = match t {
        cadcraft_doc::Transparency::Percent(p) => p,
        cadcraft_doc::Transparency::ByBlock => block,
        cadcraft_doc::Transparency::ByLayer => layer,
    };
    t.min(MAX_TRANSPARENCY)
}

/// The width in mm that the "Default" lineweight stands for: `LWDEFAULT` (hundredths of a mm,
/// 0 to 211), 0.25 mm when it is unset or out of range.
pub(crate) fn default_lineweight(d: &Drawing) -> f32 {
    match d.header.i64("LWDEFAULT", 25) {
        v @ 0..=211 => v as f32 / 100.0,
        _ => 0.25,
    }
}
