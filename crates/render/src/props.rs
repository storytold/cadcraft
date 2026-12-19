use super::display::MAX_TRANSPARENCY;
use super::{Color, Ctx, Drawing, Entity, Ink, Lineweight, ink};

/// An object's colour, lineweight (mm), linetype, linetype scale, visibility, the transparency
/// of the layer it is drawn on (for ByLayer, see [`transparency`]) and its locked-layer fade.
type Resolved = (Ink, f32, Option<cadcraft_doc::Linetype>, f64, bool, u8, u8);

pub(crate) fn resolve(ctx: &Ctx, e: &Entity, plotting: bool, linetypes: bool) -> Resolved {
    // A selection through a viewport counts a point on Defpoints inside a block whatever the
    // viewport freezes.
    let kept = ctx.selecting && ctx.depth > 0 && cadcraft_doc::point_on_defpoints(e);
    resolve_in(ctx, &e.common, plotting, linetypes, if kept { &[] } else { ctx.frozen })
}

/// [`resolve`] for an object's properties `c`.
pub(crate) fn resolve_common(ctx: &Ctx, c: &cadcraft_doc::Common, plotting: bool, linetypes: bool) -> Resolved {
    resolve_in(ctx, c, plotting, linetypes, ctx.frozen)
}

/// [`resolve_common`] with `frozen` as the layers the viewport leaves out.
fn resolve_in(ctx: &Ctx, c: &cadcraft_doc::Common, plotting: bool, linetypes: bool, frozen: &[String]) -> Resolved {
    let d = ctx.d;
    let visible = layer_shown(d, frozen, ctx.block_layer.as_deref(), &c.layer, c.visible, plotting);
    // Layer "0" inside a block takes the insert's layer.
    let layer_name = effective_layer(ctx, &c.layer);
    let layer = d.layer(layer_name);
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
    let lt = linetypes.then(|| d.linetype(lt_name)).flatten().filter(|l| !l.pattern.is_empty()).cloned();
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

/// The layer an object with layer `layer` draws on: layer "0" takes the referring block's layer
/// `block_layer` (none at the top level), as [`resolve_common`] resolves it.
pub(crate) fn effective_layer<'a>(ctx: &'a Ctx, layer: &'a str) -> &'a str {
    if layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { layer }
}

/// Whether an object is drawn, from the two properties that decide visibility: `layer` (with layer "0"
/// taking `block_layer`, the referring block's effective layer) and the object's own `visible`
/// flag. Borrows both, so a pick that only needs the Boolean copies nothing.
pub(crate) fn layer_shown(d: &Drawing, frozen: &[String], block_layer: Option<&str>, layer: &str, visible: bool, plotting: bool) -> bool {
    let layer_name = if layer == "0" { block_layer.unwrap_or("0") } else { layer };
    let layer = d.layer(layer_name);
    visible && layer.is_none_or(|l| l.visible() && (!plotting || l.plot)) && !frozen.iter().any(|f| f.eq_ignore_ascii_case(layer_name))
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
