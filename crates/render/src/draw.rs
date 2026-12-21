use super::blocks::{insert, proxy, sub_ctx};
use super::dim_draw::{
    MAX_FILL_SOLIDS, MAX_FILL_TEXTS, block_text_box, dim_text_fill, dimension, dimension_in_space, in_paper, solid_covers, starts_text_marks,
    style_ink,
};
use super::display::{NO_LAYER, VIEWPORT_CONTENT};
use super::linetype::Layout;
use super::props::{resolve, transparency};
use super::text_entity::{mtext, place_text_entity};
use super::{
    Builder, Ctx, DimGeometry, Drawing, Entity, EntityKind, Handle, Ink, Mat3, Polyline, Prim, Vec2, dim, fill, hatch, linetype, linetype_text,
    mline, point, table, tolerance, wide,
};
use cadcraft_geom::{Bounds2, Segment};

/// The layer `e` is drawn on, as an index in the layer table: layer 0 inside a block is the
/// block reference's layer.
fn entity_layer(ctx: &Ctx, e: &Entity) -> u32 {
    let name = if e.common.layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { e.common.layer.as_str() };
    ctx.d.layers.iter().position(|l| l.name.eq_ignore_ascii_case(name)).and_then(|i| u32::try_from(i).ok()).unwrap_or(NO_LAYER)
}

pub(crate) fn entity(b: &mut Builder, ctx: &Ctx, e: &Entity) {
    // Hidden by ISOLATEOBJECTS / HIDEOBJECTS (and so in viewports and plots too). A cancelled
    // build stops here (block contents come through here too).
    if ctx.d.is_hidden_object(e.handle) || b.opts.cancelled() {
        return;
    }
    // Once the build holds all the points or primitives it may, nothing more is drawn (or
    // computed).
    if b.spent() {
        b.list.truncated = true;
        return;
    }
    // The entity's named plot style and transparency (set by `entity_parts`), for everything it
    // draws (block contents set their own).
    let (saved, saved_transparency) = (b.named, (b.transparency, b.own_transparency));
    b.named = b.styles.and_then(|s| s.named_index(ctx, &e.common));
    entity_parts(b, ctx, e);
    b.named = saved;
    (b.transparency, b.own_transparency) = saved_transparency;
    if b.plotting && b.list.prim_layers.len() < b.list.prims.len() {
        // What it drew that its block contents didn't claim is on its own layer.
        let layer = entity_layer(ctx, e);
        let from = b.list.prim_layers.len();
        b.list.prim_layers.resize(b.list.prims.len(), layer);
        if ctx.top == VIEWPORT_CONTENT {
            // Model space seen through a viewport is clipped into the layout's list; the layer
            // travels in the handle until then (see [`take_viewport_layers`]).
            for p in b.list.prims.iter_mut().skip(from) {
                p.handle = Handle(u64::from(layer));
            }
        }
    }
}

/// Set the transparency `e` draws with: its own (with transparency display on), at least its
/// locked layer's `fade` on screen, which shows even when transparency display is off. Returns
/// its own, without the fade: what a block's ByBlock children inherit.
fn shown_transparency(b: &mut Builder, ctx: &Ctx, e: &Entity, layer_transparency: u8, fade: u8) -> u8 {
    let fade = if b.opts.on_screen { fade } else { 0 };
    let own = if b.opts.transparency { transparency(e.common.transparency, layer_transparency, ctx.block_transparency) } else { 0 };
    b.transparency = own.max(fade);
    b.own_transparency = own;
    own
}

/// While a reference is edited in place (REFEDIT), everything outside the working set is faded by
/// XFADECTL percent on screen: how much `e` fades (0 when it doesn't).
fn refedit_fade(b: &Builder, ctx: &Ctx, e: &Entity) -> u8 {
    match b.fade {
        Some(f) if !b.plotting && !f.working.contains(&if ctx.depth == 0 { e.handle } else { ctx.top }) => f.percent,
        _ => 0,
    }
}

fn entity_parts(b: &mut Builder, ctx: &Ctx, e: &Entity) {
    // A top-level annotative object draws at the view's annotation scale: a viewport's scale for
    // model space seen through it, else the drawing's (CANNOSCALE in model space, 1:1 on paper).
    if ctx.depth == 0 && cadcraft_doc::is_annotative(e) {
        let mode = if ctx.top == VIEWPORT_CONTENT {
            cadcraft_doc::anno_draw(e, 1.0 / ctx.xf.scale_factor().max(1e-12), ctx.d.anno_all_visible())
        } else {
            ctx.d.anno_draw(e)
        };
        match mode {
            cadcraft_doc::AnnoDraw::Hidden => return,
            cadcraft_doc::AnnoDraw::Scaled { factor, by } => {
                let mut scaled = ctx.d.anno_placed(e, factor, by);
                scaled.common.anno_scales.clear();
                return entity_parts(b, ctx, &scaled);
            }
            cadcraft_doc::AnnoDraw::Plain => {}
        }
    }
    let (rgb, lw, lt, ltscale, visible, layer_transparency, fade) = resolve(ctx, e, b.plotting);
    if !visible {
        return;
    }
    let fade = fade.max(refedit_fade(b, ctx, e));
    let own = shown_transparency(b, ctx, e, layer_transparency, fade);
    // A plot style's linetype replaces the object's.
    let lt = match b.styles.and_then(|s| s.linetype(rgb, b.named)) {
        Some(over) => over,
        None => lt,
    };
    let tol = b.opts.tolerance / ctx.xf.scale_factor().max(1e-12);
    let lw = if b.opts.lineweights { lw } else { 0.0 };
    // Stroke a run with the entity's linetype in colour `col`, laid out as `how` says.
    let stroke_in = |b: &mut Builder, col: Ink, pts: &[Vec2], how: Layout| match lt.as_ref().filter(|_| b.opts.linetypes) {
        Some(lt) => {
            let min = b.opts.min_dash / ctx.xf.scale_factor().max(1e-12);
            let dashes = linetype::apply_as(pts, lt, ltscale, min, how, b);
            let laid = dashes.is_some();
            for dash in dashes.unwrap_or_else(|| vec![pts.to_vec()]) {
                if dash.len() == 1 {
                    if let Some(p) = dash.first() {
                        b.point(ctx, col, *p);
                    }
                } else {
                    b.polyline(ctx, col, lw, &dash);
                }
            }
            // Text and shapes embedded in the linetype (shapes when their SHX file is found), on
            // a run whose dashes were laid out.
            if b.opts.text && laid {
                for sh in linetype_text::texts(ctx.d, pts, lt, ltscale, min, how) {
                    b.shaped(ctx, col, lw, &sh);
                }
            }
        }
        None => b.polyline(ctx, col, lw, pts),
    };
    // The same in the entity's own colour.
    let stroke_as = |b: &mut Builder, pts: &[Vec2], how: Layout| stroke_in(b, rgb, pts, how);
    let stroke = |b: &mut Builder, pts: &[Vec2]| stroke_as(b, pts, Layout::Open);
    // A polyline's centre line: with PLINEGEN the pattern runs along the whole of it (stretched
    // around a closed one from its second vertex, as AutoCAD lays it); otherwise it restarts at
    // every vertex.
    let centre_line = |b: &mut Builder, p: &cadcraft_doc::LwPolyline| {
        let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
        if b.straight {
            straight_sides(b, ctx, rgb, lw, &pl);
        } else if p.plinegen && p.closed {
            stroke_as(b, &pl.tessellate(tol), Layout::Closed { anchor: wide::second_vertex_at(p, tol) });
        } else if !b.opts.linetypes || p.plinegen || lt.is_none() {
            stroke(b, &pl.tessellate(tol));
        } else {
            for s in pl.segments() {
                let mut pts = Vec::new();
                s.tessellate(tol, &mut pts);
                stroke(b, &pts);
            }
        }
    };
    match &e.kind {
        // Attribute glyphs and view-dependent point markers are not geometric edges.
        EntityKind::AttDef(_) | EntityKind::Point(_) if b.straight => {}
        EntityKind::Text(t) => {
            if !b.opts.text {
                return;
            }
            let upright;
            let t = if e.common.matches_layout_orientation() && t.rotation != 0.0 {
                upright = cadcraft_doc::Text { rotation: 0.0, ..t.clone() };
                &upright
            } else {
                t
            };
            let (sh, _) = place_text_entity(ctx.d, t, &t.value);
            b.shaped(ctx, rgb, lw, &sh);
        }
        EntityKind::AttDef(a) => {
            let (sh, _) = place_text_entity(ctx.d, &a.text, &a.tag);
            b.shaped(ctx, rgb, lw, &sh);
        }
        EntityKind::MText(t) => {
            if !b.opts.text {
                return;
            }
            if e.common.matches_layout_orientation() && t.rotation != 0.0 {
                mtext(b, ctx, &e.common.layer, &cadcraft_doc::MText { rotation: 0.0, ..t.clone() }, rgb, lw);
            } else {
                mtext(b, ctx, &e.common.layer, t, rgb, lw);
            }
        }
        EntityKind::Insert(ins) => insert(b, ctx, e, ins, rgb, own),
        EntityKind::Dimension(dm) => draw_dimension(b, ctx, e, dm, lw, (lt.as_ref(), ltscale), own),
        EntityKind::Hatch(h) => hatch::draw(b, ctx, e, h, rgb, lw, tol),
        EntityKind::MLine(m) => mline::draw(b, ctx, e, m, rgb, lw, tol),
        EntityKind::LwPolyline(p) if (p.const_width > 0.0 || p.vertices.iter().any(|v| v.start_width > 0.0 || v.end_width > 0.0)) && !b.straight => {
            if b.opts.fill && ctx.d.header.i64("FILLMODE", 1) != 0 {
                // The GPU canvas has no MSAA: a band narrower than a pixel lights only where it
                // covers pixel centres, so whole sides vanish at some zooms (#1434). On screen the
                // centre line is drawn too, as a hairline (wide bands are drawn without lineweight),
                // so a thin band still shows as a one-pixel line. Always, not below a threshold:
                // the list serves a whole band of zooms. Plots and exports draw the band alone, and
                // a transparent band gets none (its alpha would add up along the centre).
                let hairline = !b.plotting && b.opts.min_dash > 0.0 && b.transparency == 0;
                match lt.as_ref().filter(|_| b.opts.linetypes) {
                    // Dashed: each dash a filled piece of the band; dots a line across it.
                    Some(lt) => {
                        let min = b.opts.min_dash / ctx.xf.scale_factor().max(1e-12);
                        let (tris, ticks, centres) = wide::dashed(p, tol, lt, ltscale, min, b);
                        b.tris(ctx, rgb, &tris);
                        if hairline {
                            for c in &centres {
                                b.hairline(ctx, rgb, c);
                            }
                        }
                        for t in &ticks {
                            match t.as_slice() {
                                [q] => b.point(ctx, rgb, *q),
                                _ => b.polyline(ctx, rgb, lw, t),
                            }
                        }
                    }
                    None => {
                        b.tris(ctx, rgb, &fill::wide_polyline(p, tol));
                        if hairline {
                            let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
                            b.hairline(ctx, rgb, &pl.tessellate(tol));
                        }
                    }
                }
            } else if b.opts.fill
                && let Some(thin) = wide_outline(b, ctx, p, (lt.as_ref().filter(|_| b.opts.linetypes), ltscale), tol, rgb, lw)
            {
                // Its segments without width have no band: their centre line.
                for run in &thin {
                    centre_line(b, run);
                }
            } else {
                // Built without fills (picking), or a band with no outline: the centre line,
                // dashed as a polyline without width is.
                centre_line(b, p);
            }
        }
        EntityKind::LwPolyline(p) => centre_line(b, p),
        EntityKind::Solid(s) | EntityKind::Trace(s) => {
            let c = &s.corners;
            let q = [c[0].xy(), c[1].xy(), c[3].xy(), c[2].xy()];
            if b.opts.fill && ctx.d.header.i64("FILLMODE", 1) != 0 {
                b.tris(ctx, rgb, &[q[0], q[1], q[2], q[0], q[2], q[3]]);
            } else {
                b.polyline(ctx, rgb, lw, &[q[0], q[1], q[2], q[3], q[0]]);
            }
        }
        EntityKind::Wipeout(w) => draw_wipeout(b, ctx, w, rgb, lw),
        EntityKind::Image(i) => draw_image(b, ctx, i, rgb, lw),
        EntityKind::Table(t) => table(b, ctx, t, rgb, lw),
        EntityKind::Tolerance(t) => tolerance::draw(b, ctx, e, t, lw, tol),
        EntityKind::Leader(l) => {
            let pts: Vec<Vec2> = l.vertices.iter().map(|v| v.xy()).collect();
            // The leader's own DIMCLRD (an override in its DSTYLE xdata) colours its line and
            // arrowhead, as a dimension's dimension line; without one it has its own colour.
            let rgb = leader_color_override(ctx, e, l).unwrap_or(rgb);
            stroke_in(b, rgb, &pts, Layout::Open);
            draw_leader_arrow(b, ctx, l, rgb, lw, &pts);
        }
        EntityKind::MLeader(m) => draw_mleader(b, ctx, e, m, rgb, lw, own),
        EntityKind::Point(p) => {
            // Relative sizes follow the view: undo the block / viewport scale.
            let view = b.opts.view_height / ctx.xf.scale_factor().max(1e-12);
            let size = point::size(ctx.d.header.f64("PDSIZE", 0.0), view);
            // A dimension's definition points are not point objects: always dots.
            let mode = if ctx.dim_block { 0 } else { ctx.d.header.i64("PDMODE", 0) };
            let fig = point::figure(mode, size, p.p.xy(), p.angle, tol);
            if fig.dot {
                b.point(ctx, rgb, p.p.xy());
            }
            for l in &fig.lines {
                b.polyline(ctx, rgb, lw, l);
            }
        }
        EntityKind::Unknown(u) if !u.graphics.is_empty() || u.is_ole_frame() => draw_unknown(b, ctx, e, u, rgb, lw, own),
        kind => draw_prims(b, ctx, kind, rgb, lw, tol, &mut |b: &mut Builder, pts: &[Vec2], how: Layout| stroke_as(b, pts, how)),
    }
}

/// The primitives a simple entity draws. A selection-only build keeps only its drawn straight
/// pieces: a line as drawn, and a curve's chord left out.
fn draw_prims(b: &mut Builder, ctx: &Ctx, kind: &EntityKind, rgb: Ink, lw: f32, tol: f64, stroke_as: &mut dyn FnMut(&mut Builder, &[Vec2], Layout)) {
    for prim in kind.prims() {
        match prim {
            Prim::Seg(s) if b.straight => straight_segment(b, ctx, rgb, lw, s),
            Prim::Seg(s) => {
                let mut pts = Vec::new();
                s.tessellate(tol, &mut pts);
                stroke_as(b, &pts, Layout::Open);
            }
            // Closed runs from angle 0 (or the ellipse's start parameter).
            Prim::Circle(_) | Prim::Ellipse(_) | Prim::Spline(_) if b.straight => {}
            Prim::Circle(c) => {
                let mut pts = Vec::new();
                c.tessellate(tol, &mut pts);
                stroke_as(b, &pts, Layout::Closed { anchor: 0.0 });
            }
            Prim::Ellipse(el) => {
                let mut pts = Vec::new();
                el.tessellate(tol, &mut pts);
                stroke_as(b, &pts, if el.is_full() { Layout::Closed { anchor: 0.0 } } else { Layout::Open });
            }
            Prim::Spline(s) => {
                let pts = s.tessellate(tol);
                stroke_as(b, &pts, Layout::Open);
            }
            Prim::Point(p) => b.point(ctx, rgb, p),
            Prim::Infinite { base, dir, ray } => b.infinite(ctx, rgb, base, dir, ray),
            Prim::Fill(pts) => {
                let tris = b.region_tris(&[pts]);
                b.tris(ctx, rgb, &tris);
            }
        }
    }
}

/// A polyline's straight sides, as a selection along a fence sees them: a curved side has no
/// straight piece, not even its chord.
fn straight_sides(b: &mut Builder, ctx: &Ctx, rgb: Ink, lw: f32, pl: &Polyline) {
    for s in pl.segments() {
        if let Segment::Line(l) = s {
            b.polyline(ctx, rgb, lw, &[l.a, l.b]);
        }
    }
}

/// A segment as a selection along a fence sees it: a line as it is drawn, and a curve left out,
/// since its chord is not a drawn straight piece.
fn straight_segment(b: &mut Builder, ctx: &Ctx, rgb: Ink, lw: f32, s: Segment) {
    if let Segment::Line(l) = s {
        b.polyline(ctx, rgb, lw, &[l.a, l.b]);
    }
}

fn draw_leader_arrow(b: &mut Builder, ctx: &Ctx, leader: &cadcraft_doc::Leader, rgb: Ink, lw: f32, pts: &[Vec2]) {
    let [tip, next, ..] = pts else { return };
    if !leader.arrow {
        return;
    }
    let (kind, size) = leader_arrow(ctx, leader);
    let arrow = dim::arrowhead(kind, *tip, (*tip - *next).normalized(), size);
    if !b.straight || !kind.has_curved_outline() {
        for outline in &arrow.lines {
            b.polyline(ctx, rgb, lw, outline);
        }
    }
    b.tris(ctx, rgb, &arrow.tris);
}

/// Fill off (FILLMODE 0): a wide polyline as the outline of its band, not its centre line. With
/// a linetype, the outline of each dash of the band (laid out as with fill on) and its dots. The
/// outline is the boundary of the band as filled: where segments meet at a corner, or the band
/// crosses itself, no edges are drawn inside it ([`crate::outline::union_outlines`]).
/// `None` when nothing was drawn (a band of no area has no outline); otherwise the runs of
/// segments without width, which have no band, for the caller to draw as centre lines.
/// `stroke`: the linetype (none without linetypes) and its scale.
fn wide_outline(
    b: &mut Builder,
    ctx: &Ctx,
    p: &cadcraft_doc::LwPolyline,
    stroke: (Option<&cadcraft_doc::Linetype>, f64),
    tol: f64,
    rgb: Ink,
    lw: f32,
) -> Option<Vec<cadcraft_doc::LwPolyline>> {
    let (lt, ltscale) = stroke;
    let (tris, ticks) = match lt {
        Some(lt) => {
            let min = b.opts.min_dash / ctx.xf.scale_factor().max(1e-12);
            let (tris, ticks, _) = wide::dashed(p, tol, lt, ltscale, min, b);
            (tris, ticks)
        }
        None => (fill::wide_polyline(p, tol), Vec::new()),
    };
    let outlines = crate::outline::union_outlines(&tris);
    if outlines.is_empty() && ticks.is_empty() {
        return None;
    }
    for o in &outlines {
        b.polyline(ctx, rgb, lw, o);
    }
    for t in &ticks {
        match t.as_slice() {
            [q] => b.point(ctx, rgb, *q),
            _ => b.polyline(ctx, rgb, lw, t),
        }
    }
    Some(thin_runs(p))
}

/// The runs of consecutive segments of `p` with no width at either end, each as an open polyline
/// without width (a closed polyline's run through its last vertex is split there).
fn thin_runs(p: &cadcraft_doc::LwPolyline) -> Vec<cadcraft_doc::LwPolyline> {
    let n = p.vertices.len();
    if p.const_width > 0.0 || n < 2 {
        return Vec::new();
    }
    let segments = if p.closed { n } else { n - 1 };
    let thin = |i: usize| p.vertices.get(i).is_some_and(|v| v.start_width <= 0.0 && v.end_width <= 0.0);
    let mut runs = Vec::new();
    let mut i = 0;
    while i < segments {
        if !thin(i) {
            i += 1;
            continue;
        }
        let start = i;
        while i < segments && thin(i) {
            i += 1;
        }
        let vertices: Vec<_> = (start..=i).filter_map(|k| p.vertices.get(k % n).copied()).collect();
        runs.push(cadcraft_doc::LwPolyline { vertices, closed: false, const_width: 0.0, elevation: p.elevation, plinegen: p.plinegen });
    }
    runs
}

/// `own`: the leader's transparency without its locked-layer fade, for its block content.
fn clip_mleader_to_block(d: &Drawing, frozen: &[String], plotting: bool, ins: &cadcraft_doc::Insert, pts: &[Vec2]) -> Option<(usize, Vec2)> {
    if pts.len() < 2 {
        return None;
    }
    let blk = d.block(&ins.block)?;
    let mut hidden: Vec<String> = frozen.to_vec();
    if plotting {
        hidden.extend(d.layers.iter().filter(|l| !l.plot).map(|l| l.name.clone()));
    }
    let mut bounds = cadcraft_doc::ViewportBounds::new(&hidden);
    let content = blk.entities.iter().filter(|e| !matches!(e.kind, EntityKind::AttDef(_))).fold(Bounds2::EMPTY, |all, e| {
        let layer_visible = e.common.layer == "0" || d.layer(&e.common.layer).is_none_or(|l| l.on && !l.frozen);
        if e.common.visible && layer_visible && !bounds.leaves_out(e) { all.union(&bounds.entity_bounds(d, e)) } else { all }
    });
    let inverse = ins.transform(blk.base.xy()).inverse()?;
    if content.is_empty() {
        return None;
    }
    for i in (1..pts.len()).rev() {
        let start = inverse.apply(pts[i - 1]);
        let end = inverse.apply(pts[i]);
        if start == end || content.contains(start) || !content.contains(end) {
            continue;
        }
        let delta = end - start;
        let axis = |a: f64, step: f64, low: f64, high: f64, enter: f64, exit: f64| {
            if step.abs() <= f64::EPSILON {
                return (a >= low && a <= high).then_some((enter, exit));
            }
            let t0 = (low - a) / step;
            let t1 = (high - a) / step;
            Some((enter.max(t0.min(t1)), exit.min(t0.max(t1))))
        };
        let Some((enter, exit)) = axis(start.x, delta.x, content.min.x, content.max.x, 0.0, 1.0) else { continue };
        let Some((enter, exit)) = axis(start.y, delta.y, content.min.y, content.max.y, enter, exit) else { continue };
        if enter > 0.0 && enter <= exit && enter <= 1.0 {
            return Some((i, ins.transform(blk.base.xy()).apply(start + delta * enter)));
        }
    }
    None
}

fn draw_mleader(b: &mut Builder, ctx: &Ctx, e: &Entity, m: &cadcraft_doc::MLeader, rgb: Ink, lw: f32, own: u8) {
    let arrow = ctx
        .d
        .mleader_styles
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(&m.style))
        .map_or(dim::Arrowhead::ClosedFilled, |s| dim::Arrowhead::parse(&s.arrow_block));
    // Straight or spline leader lines; block content draws like a block reference.
    for mut pts in m.leader_paths() {
        if m.leader_ends.is_empty()
            && let Some(ins) = &m.block
            && let Some((at, entry)) = clip_mleader_to_block(ctx.d, ctx.frozen, b.plotting, ins, &pts)
        {
            pts.truncate(at);
            pts.push(entry);
        }
        // A spline leader draws a curve: a selection along a fence takes no chord of it. With
        // only two points it draws a straight line (`leader_paths` samples longer paths only).
        if b.straight && m.spline && pts.len() > 2 {
            continue;
        }
        b.polyline(ctx, rgb, lw, &pts);
        if let (Some(a), Some(n)) = (pts.first(), pts.get(1)) {
            let head = dim::arrowhead(arrow, *a, (*a - *n).normalized(), m.arrow_size);
            if !b.straight || !arrow.has_curved_outline() {
                for outline in &head.lines {
                    b.polyline(ctx, rgb, lw, outline);
                }
            }
            b.tris(ctx, rgb, &head.tris);
        }
    }
    if let Some(t) = &m.text {
        let land = m.landing.xy();
        let dir = if t.insert.x >= land.x { 1.0 } else { -1.0 };
        if m.leader_ends.is_empty() {
            b.polyline(ctx, rgb, lw, &[land, land + Vec2::new(m.dogleg * dir, 0.0)]);
        }
        if b.opts.text {
            mtext(b, ctx, &e.common.layer, t, rgb, lw);
        }
    }
    if let Some(ins) = &m.block {
        if m.leader_ends.is_empty() && m.dogleg > 0.0 && !m.leaders.is_empty() {
            let land = m.landing.xy();
            let dir = if ins.insert.x >= land.x { 1.0 } else { -1.0 };
            let mut dogleg = vec![land, land + Vec2::new(m.dogleg * dir, 0.0)];
            if let Some((at, entry)) = clip_mleader_to_block(ctx.d, ctx.frozen, b.plotting, ins, &dogleg) {
                dogleg.truncate(at);
                dogleg.push(entry);
            }
            b.polyline(ctx, rgb, lw, &dogleg);
        }
        insert(b, ctx, e, ins, rgb, own);
    }
}

/// The picture of the OLE object `u`, when the drawing holds one. The key is a hash of the whole object, so it is made once
/// per object and kept in the builder (the entities of a block are the same ones in every copy of it); a drawing without
/// pictures hashes nothing.
fn ole_picture<'a>(b: &mut Builder, ctx: &Ctx<'a>, u: &cadcraft_doc::Unknown) -> Option<&'a std::sync::Arc<cadcraft_doc::Raster>> {
    if !ctx.d.rasters.has_ole() {
        return None;
    }
    let at = u.tags.as_ptr() as usize;
    let cached = b.ole_keys.borrow().get(&at).copied();
    let key = cached.unwrap_or_else(|| {
        let key = cadcraft_doc::ole_key(&u.tags);
        b.ole_keys.borrow_mut().insert(at, key);
        key
    });
    ctx.d.rasters.get_ole(key?)
}

/// A record kept as read that draws something: a proxy its proxy graphics, and an OLE object its
/// frame, from its two corner points (its content is not drawn). `own`: the proxy's transparency
/// without its locked-layer fade, for its graphics.
fn draw_unknown(b: &mut Builder, ctx: &Ctx, e: &Entity, u: &cadcraft_doc::Unknown, rgb: Ink, lw: f32, own: u8) {
    // A picture the drawing was opened with is drawn inside the frame, and comes before proxy graphics: when the
    // proxy draws only part of the object, the picture is the whole of it.
    let q = if u.is_ole_frame() { cadcraft_doc::ole_frame(&u.tags) } else { None };
    let picture = q.and_then(|_| ole_picture(b, ctx, u));
    if !u.graphics.is_empty() && picture.is_none() {
        proxy(b, ctx, e, u, own);
    } else if let Some(q) = q {
        if let Some(r) = picture {
            let (w, h) = (f64::from(r.width()), f64::from(r.height()));
            // The frame's corners can come in any order: the picture stands upright in the rectangle they span.
            let (lo, hi) = (Vec2::new(q[0].x.min(q[2].x), q[0].y.min(q[2].y)), Vec2::new(q[0].x.max(q[2].x), q[0].y.max(q[2].y)));
            let (ll, lr, ul) = (lo, Vec2::new(hi.x, lo.y), Vec2::new(lo.x, hi.y));
            let image = cadcraft_doc::Image {
                insert: cadcraft_geom::Vec3::new(ll.x, ll.y, 0.0),
                u: cadcraft_geom::Vec3::new((lr.x - ll.x) / w, (lr.y - ll.y) / w, 0.0),
                v: cadcraft_geom::Vec3::new((ul.x - ll.x) / h, (ul.y - ll.y) / h, 0.0),
                size: Vec2::new(w, h),
                path: String::new(),
                name: String::new(),
                clip: Vec::new(),
                clipping: false,
                display: 7,
                brightness: 50,
                contrast: 50,
                fade: 0,
                pixel_size: Vec2::new(1.0, 1.0),
                resolution_units: 0,
            };
            b.image(ctx, rgb, &image, r);
        }
        b.polyline(ctx, rgb, lw, &q);
    }
}

fn draw_image(b: &mut Builder, ctx: &Ctx, i: &cadcraft_doc::Image, rgb: Ink, lw: f32) {
    let o = i.insert.xy();
    let u = i.u.xy() * i.size.x;
    let v = i.v.xy() * i.size.y;
    // Display flag 1: show the image.
    let show_image = i.display & 1 != 0;
    let raster = if show_image { ctx.d.rasters.get(&i.path) } else { None };
    if let Some(r) = raster {
        b.image(ctx, rgb, i, r);
    }
    // The frame per IMAGEFRAME, as WIPEOUTFRAME and XCLIPFRAME: 0 = none, 1 = shown and plotted,
    // 2 = shown but not plotted. The pixels, placement and clip boundary are the same in every
    // mode.
    let frame = match ctx.d.header.i64("IMAGEFRAME", 1) {
        0 => false,
        2 => !b.plotting,
        _ => true,
    };
    if frame {
        b.polyline(ctx, rgb, lw, &[o, o + u, o + u + v, o + v, o]);
    }
    // An image with no pixels keeps a diagonal marker on screen even when its border is hidden.
    if raster.is_none() && (frame || (show_image && !b.plotting)) {
        b.polyline(ctx, rgb, lw, &[o, o + u + v]);
        b.polyline(ctx, rgb, lw, &[o + u, o + v]);
    }
}

fn draw_wipeout(b: &mut Builder, ctx: &Ctx, w: &cadcraft_doc::Wipeout, rgb: Ink, lw: f32) {
    // Hide what was drawn before it (draw order), then the frame per WIPEOUTFRAME:
    // 0 = none, 1 = shown and plotted, 2 = shown but not plotted.
    if b.opts.fill {
        let n = b.list.prims.len();
        let tris = b.region_tris(std::slice::from_ref(&w.boundary));
        b.tris(ctx, rgb, &tris);
        b.mask(n);
    }
    let frame = match ctx.d.header.i64("WIPEOUTFRAME", 1) {
        0 => false,
        2 => !b.plotting,
        _ => true,
    };
    if frame {
        b.polyline(ctx, rgb, lw, &w.closed_boundary());
    }
}

/// `stroke`: the linetype and its scale; `own`: the dimension's transparency without its
/// locked-layer fade, which its block's ByBlock children inherit.
fn draw_dimension(
    b: &mut Builder,
    ctx: &Ctx,
    e: &Entity,
    dm: &cadcraft_doc::Dimension,
    lw: f32,
    stroke: (Option<&cadcraft_doc::Linetype>, f64),
    own: u8,
) {
    let (lt, ltscale) = stroke;
    // A dimension inside a block whose own block leads back to that block (it is the block, or
    // they lie on a loop of references, dimensions and multileaders) is drawn from its definition
    // points, as one whose block is missing is (see `loops`, #1923).
    if let Some(blk) = dm.block.as_ref().and_then(|n| ctx.d.block(n))
        && ctx.depth < cadcraft_doc::MAX_BLOCK_DEPTH
        && !ctx.block.is_some_and(|outer| b.leads_back(ctx.d, outer, blk))
    {
        // DXF group 12: a moved dimension keeps its `*D` block where it was and the offset in
        // the insertion point, so the block draws translated by it (#2634).
        let off = dm.insertion_point.xy();
        let sub = Ctx { block: Some(blk), block_pstyle: b.named, block_transparency: own, dim_block: true, ..sub_ctx(ctx, e, Mat3::translate(off)) };
        // DIMTFILL: the block's MTEXT carries no background mask here, so a background
        // around each of the block's texts is drawn before the block's first text or first
        // line of the text's marks, except for a text that a SOLID of the block covers.
        let style = ctx.d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
        let g = if style.text_fill != 0 { dimension_in_space(ctx.d, dm, in_paper(ctx)) } else { DimGeometry::default() };
        let gap = style.text_gap.abs() * style.effective_scale(ctx.d.header.f64("DIMSCALE", 1.0));
        let boxes: Vec<Vec<Vec2>> = if g.text_fill.is_empty() {
            Vec::new()
        } else {
            let solids: Vec<&Entity> =
                blk.entities.iter().map(|be| &**be).filter(|be| matches!(be.kind, EntityKind::Solid(_))).take(MAX_FILL_SOLIDS).collect();
            // A text's own box (no gap): a SOLID holding all its corners is its background.
            let covered = |be: &Entity| block_text_box(ctx.d, be, 0.0).is_some_and(|t| solids.iter().any(|s| t.iter().all(|p| solid_covers(s, *p))));
            blk.entities
                .iter()
                .filter(|be| matches!(be.kind, EntityKind::MText(_) | EntityKind::Text(_)))
                .take(MAX_FILL_TEXTS)
                .filter(|be| !covered(be))
                .filter_map(|be| block_text_box(ctx.d, be, gap))
                .map(|mut corners| {
                    corners.iter_mut().for_each(|c| *c += off);
                    corners
                })
                .collect()
        };
        let mut fill_pending = !boxes.is_empty();
        for be in blk.entities.iter() {
            if !b.expand() {
                break;
            }
            if fill_pending && starts_text_marks(be, &g) {
                for corners in &boxes {
                    dim_text_fill(b, ctx, e, &style, corners);
                }
                fill_pending = false;
            }
            entity(b, &sub, be);
        }
    } else {
        dimension(b, ctx, e, dm, lw, lt, ltscale);
    }
}

/// Draw a polyline with a linetype (None: continuous).
pub(crate) fn stroke_with(b: &mut Builder, ctx: &Ctx, rgb: Ink, lw: f32, lt: Option<&cadcraft_doc::Linetype>, ltscale: f64, pts: &[Vec2]) {
    match lt.filter(|_| b.opts.linetypes) {
        Some(lt) => {
            let min = b.opts.min_dash / ctx.xf.scale_factor().max(1e-12);
            for dash in linetype::apply(pts, lt, ltscale, min, b) {
                match dash.as_slice() {
                    [p] => b.point(ctx, rgb, *p),
                    _ => b.polyline(ctx, rgb, lw, &dash),
                }
            }
        }
        None => b.polyline(ctx, rgb, lw, pts),
    }
}

fn table(b: &mut Builder, ctx: &Ctx, t: &cadcraft_doc::Table, rgb: Ink, lw: f32) {
    table::draw(b, ctx, t, rgb, lw);
}

/// The arrowhead a leader draws at its first vertex and its size, from the leader's dimension
/// style with the leader's own overrides applied (as a dimension applies its overrides):
/// DIMLDRBLK ("" = closed filled), and DIMASZ × DIMSCALE (the drawing's DIMSCALE when the
/// style's is 0). A leader whose style is missing draws with the default style's values.
fn leader_arrow(ctx: &Ctx, l: &cadcraft_doc::Leader) -> (dim::Arrowhead, f64) {
    let st = ctx.d.dim_style(&l.style).cloned().unwrap_or_default().with_overrides(&l.overrides);
    let scale = if st.annotative {
        if in_paper(ctx) {
            1.0
        } else if ctx.top == super::display::VIEWPORT_CONTENT {
            1.0 / ctx.xf.scale_factor().max(1e-12)
        } else {
            ctx.d.current_anno_scale().factor()
        }
    } else {
        st.effective_scale(ctx.d.header.f64("DIMSCALE", 1.0))
    };
    let size = st.arrow_size * scale;
    (dim::Arrowhead::parse(&st.leader_arrow_block), size)
}

/// The colour a leader's own DIMCLRD override gives its line and arrowhead (ByBlock = the
/// leader's own colour, as on a dimension); `None` when the leader does not override DIMCLRD,
/// and it draws in its own colour.
fn leader_color_override(ctx: &Ctx, e: &Entity, l: &cadcraft_doc::Leader) -> Option<Ink> {
    if !l.overrides.keys().any(|k| cadcraft_doc::DimStyle::field_name(k) == Some("dimLineColor")) {
        return None;
    }
    let st = ctx.d.dim_style(&l.style).cloned().unwrap_or_default().with_overrides(&l.overrides);
    Some(style_ink(ctx, e, st.dim_line_color))
}

#[cfg(test)]
mod mleader_tests {
    use super::*;
    use cadcraft_doc::{Block, Common, Insert, Layer};
    use cadcraft_geom::Vec3;
    use std::sync::Arc;

    #[test]
    fn block_leader_stops_at_transformed_block_boundary() {
        let mut d = Drawing::new_imperial();
        let mut block = Block::new("BOX");
        for (i, (a, b)) in [
            (Vec3::new(-2.0, -1.0, 0.0), Vec3::new(2.0, -1.0, 0.0)),
            (Vec3::new(2.0, -1.0, 0.0), Vec3::new(2.0, 1.0, 0.0)),
            (Vec3::new(2.0, 1.0, 0.0), Vec3::new(-2.0, 1.0, 0.0)),
            (Vec3::new(-2.0, 1.0, 0.0), Vec3::new(-2.0, -1.0, 0.0)),
        ]
        .into_iter()
        .enumerate()
        {
            block.entities.push(Entity {
                handle: Handle(u64::try_from(i + 1).unwrap_or(1)),
                common: Common::default(),
                kind: EntityKind::Line(cadcraft_doc::Line { a, b }),
            });
        }
        d.blocks.insert(block.name.clone(), Arc::new(block));
        let ins = Insert {
            block: "BOX".into(),
            insert: Vec3::new(10.0, 0.0, 0.0),
            scale: Vec3::new(2.0, 1.0, 1.0),
            rotation: std::f64::consts::FRAC_PI_2,
            ..Insert::default()
        };
        let mut points = vec![Vec2::new(10.0, 10.0), ins.insert.xy()];

        let clip = clip_mleader_to_block(&d, &[], false, &ins, &points).unwrap();
        points.truncate(clip.0);
        points.push(clip.1);

        assert!(points[1].near(Vec2::new(10.0, 4.0), 1e-9), "{:?}", points[1]);
    }

    #[test]
    fn block_leader_preserves_entry_after_trailing_interior_points() {
        let mut d = Drawing::new_imperial();
        let mut block = Block::new("BOX");
        block.entities.push(Entity {
            handle: Handle(1),
            common: Common::default(),
            kind: EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-2.0, -2.0, 0.0), b: Vec3::new(2.0, 2.0, 0.0) }),
        });
        d.blocks.insert(block.name.clone(), Arc::new(block));
        let ins = Insert { block: "BOX".into(), ..Insert::default() };
        let points = [Vec2::new(0.0, 8.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 0.0)];

        let (index, entry) = clip_mleader_to_block(&d, &[], false, &ins, &points).unwrap();
        assert_eq!(index, 1);
        assert!(entry.near(Vec2::new(0.0, 2.0), 1e-9), "{entry:?}");
    }

    #[test]
    fn block_leader_bounds_follow_nested_inserts_and_visibility() {
        let mut d = Drawing::new_imperial();
        d.layers.push(Layer { name: "HIDDEN".into(), plot: false, ..Layer::default() });

        let mut inner = Block::new("INNER");
        inner.entities.push(Entity {
            handle: Handle(1),
            common: Common::default(),
            kind: EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(-1.0, -1.0, 0.0), b: Vec3::new(1.0, 1.0, 0.0) }),
        });
        d.blocks.insert(inner.name.clone(), Arc::new(inner));

        let mut outer = Block::new("OUTER");
        outer.entities.push(Entity {
            handle: Handle(2),
            common: Common::default(),
            kind: EntityKind::Insert(Insert { block: "INNER".into(), insert: Vec3::new(5.0, 0.0, 0.0), ..Insert::default() }),
        });
        outer.entities.push(Entity {
            handle: Handle(3),
            common: Common { layer: "HIDDEN".into(), ..Common::default() },
            kind: EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(20.0, -5.0, 0.0), b: Vec3::new(40.0, 5.0, 0.0) }),
        });
        d.blocks.insert(outer.name.clone(), Arc::new(outer));
        let ins = Insert { block: "OUTER".into(), ..Insert::default() };
        let nested = clip_mleader_to_block(&d, &["HIDDEN".into()], false, &ins, &[Vec2::new(5.0, 5.0), Vec2::new(5.0, 0.0)])
            .expect("nested block geometry must contribute");
        assert!(nested.1.near(Vec2::new(5.0, 1.0), 1e-9), "{nested:?}");

        let hidden_path = [Vec2::new(30.0, 10.0), Vec2::new(30.0, 0.0)];
        assert!(clip_mleader_to_block(&d, &["HIDDEN".into()], false, &ins, &hidden_path).is_none());
        assert!(clip_mleader_to_block(&d, &[], true, &ins, &hidden_path).is_none());
    }
}
