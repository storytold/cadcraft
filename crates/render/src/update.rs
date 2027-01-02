//! Bringing a display list up to date after an edit by building only the objects that changed.
//!
//! A full build draws every object of the space again. After an edit nearly all of them draw what
//! they drew before, so their part of the list is copied and only the changed objects are built.
//! The result is the list a full build makes: the same primitives, in the same drawing order.

use std::ops::Range;
use std::sync::Arc;

use super::pipeline::build_model_objects;
use super::relayered::Relayered;
use super::{
    Bounds2, DPrim, DisplayList, Drawing, Entity, Kind, MAX_BLOCK_EXPANSION, MAX_DASH_ELEMENTS, MAX_DISPLAY_POINTS, MAX_DISPLAY_PRIMS, Options, Vec2,
    point,
};
use cadcraft_doc::{Header, Space};

/// Block contents counted in a list cut at [`MAX_BLOCK_EXPANSION`] at which it is built whole again.
const MAX_CUT_EXPANSION: usize = 4 * MAX_BLOCK_EXPANSION;

/// What [`rebuild_changed`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Updated {
    /// The list is that of the edited drawing now.
    Yes,
    /// It was already: nothing the list shows has changed.
    Same,
    /// The list is as it was, and not that of the edited drawing: everything has to be built.
    No,
}

/// Bring `list`, built of `before` with `opts`, up to date with `after`: it becomes what
/// [`crate::build`] makes of `after`. `view_height` is the height a build would be given now
/// ([`Options::view_height`]). Only model space is brought up to date.
///
/// [`DisplayList::expanded`] and [`DisplayList::dash_elements`] still count the objects that were
/// replaced, so they are at least what a build would count. In a list that had left something out at a limit
/// ([`DisplayList::truncated`]) the changed objects are drawn up to the limit, and what an unchanged
/// object lacked it still lacks until the next build, even when objects that went make room for it.
///
/// Layers that changed are taken in too: the objects drawn with them are built. When that is most
/// of the drawing, or the edit reaches past the objects it changed (a style, a block or a drawing
/// variable changed, or the drawing order), everything has to be built.
pub fn rebuild_changed(list: &mut DisplayList, before: &Drawing, after: &Drawing, space: &Space, opts: &Options, view_height: f64) -> Updated {
    if *space != Space::Model || opts.plot_style_table.is_some() || opts.view_twist != 0.0 {
        return Updated::No;
    }
    let plot = !(list.prim_layers.is_empty() && list.texts.is_empty() && list.pens.is_empty());
    if plot || list.sheet.is_some() || !same_surroundings(before, after) {
        return Updated::No;
    }
    // Points sized by the view height were drawn for another one.
    let sized_by_view = after.header.f64("PDSIZE", 0.0) <= 0.0 && point::sized(after.header.i64("PDMODE", 0));
    if sized_by_view && !(opts.view_height > 0.0 && opts.view_height == view_height) {
        return Updated::No;
    }
    // A run drawn continuous past a dash limit is not marked, so what goes can't be taken off their
    // count, and a build may have dashes for it now.
    if list.undashed > 0 {
        return Updated::No;
    }
    // Block contents are counted afresh by a full build now and then: a list cut at the limit can
    // hold more of them after an edit, whose objects have the whole limit to themselves.
    if list.truncated && list.expanded >= MAX_CUT_EXPANSION {
        return Updated::No;
    }
    let relayered = Relayered::between(before, after);
    // Hiding layers makes room in a list cut at a limit for what was left out of it.
    if list.truncated && !relayered.is_empty() {
        return Updated::No;
    }
    let Some(changes) = Changes::between(list, before, after, &relayered) else { return Updated::No };
    if changes.at.is_empty() {
        return Updated::Same;
    }
    if !relayered.is_empty() && changes.build.len() > after.model.len() / 4 * 3 {
        return Updated::No;
    }
    let fresh = build_model_objects(after, &changes.build, opts);
    // The most the list can hold now, so that it stays within the limits of a build.
    let points = [&list.verts, &list.tris, &fresh.verts, &fresh.tris].iter().map(|v| v.len()).sum::<usize>();
    let expanded = list.expanded.saturating_add(fresh.expanded);
    let fits = points <= MAX_DISPLAY_POINTS
        && list.prims.len() + fresh.prims.len() <= MAX_DISPLAY_PRIMS
        && (list.truncated || (expanded <= MAX_BLOCK_EXPANSION && !fresh.truncated));
    // Dashes are counted as block contents are: those of the objects that went still count.
    let dash_elements = list.dash_elements.saturating_add(fresh.dash_elements);
    if opts.cancelled() || !fits || fresh.undashed > 0 || dash_elements > MAX_DASH_ELEMENTS {
        return Updated::No;
    }
    let Some(splices) = changes.splices(&fresh) else { return Updated::No };
    if !apply(list, &fresh, splices) {
        return Updated::No;
    }
    list.expanded = expanded;
    list.dash_elements = dash_elements;
    // Only a list already cut at a limit takes on changed objects that were (`fits`).
    list.left_out |= fresh.left_out;
    Updated::Yes
}

/// Whether everything an unchanged object of model space is drawn from, other than itself, is the
/// same in both drawings.
fn same_surroundings(a: &Drawing, b: &Drawing) -> bool {
    // Every field is named, so that a new one has to be placed here.
    let Drawing {
        header,
        foreign: _,
        // Compared by [`Relayered`].
        layers: _,
        linetypes,
        text_styles,
        dim_styles,
        mleader_styles,
        table_styles,
        mline_styles,
        blocks,
        // Compared object by object.
        model: _,
        model_page: _,
        model_layout_flags: _,
        layouts: _,
        active_layout: _,
        page_setups: _,
        file_page_setups: _,
        views: _,
        vports: _,
        ucss: _,
        layer_states: _,
        groups: _,
        plot_style_tables: _,
        constraints: _,
        parametric: _,
        scales,
        handseed: _,
        handle_floor: _,
        passed_over: _,
        reserved_handles: _,
        hidden_objects,
        ucs_previous: _,
        read_notes: _,
        refedit,
        skipped_records: _,
        portable_fonts: _,
        rasters,
        proxy_layers,
        proxy_linetypes,
    } = a;
    refedit.is_none()
        && b.refedit.is_none()
        && rasters.same_as(&b.rasters)
        && blocks.len() == b.blocks.len()
        && blocks.iter().zip(b.blocks.iter()).all(|((n, x), (m, y))| Arc::ptr_eq(x, y) && n == m)
        && draws_alike(header, &b.header)
        && *linetypes == b.linetypes
        && *text_styles == b.text_styles
        && *dim_styles == b.dim_styles
        && *mleader_styles == b.mleader_styles
        && *table_styles == b.table_styles
        && *mline_styles == b.mline_styles
        && *scales == b.scales
        && *hidden_objects == b.hidden_objects
        && *proxy_layers == b.proxy_layers
        && *proxy_linetypes == b.proxy_linetypes
}

/// The drawing variables the canvas shows nothing of: the properties of objects drawn from now on,
/// the next handle, and the copies of the layers that LAYERP and LAYUNISO put back, with the layer
/// that was current and whether LAYERP keeps it on. Making another layer current sets four of them.
const NOT_DRAWN: [&str; 11] = [
    "CADCRAFT_LAYERP",
    "CADCRAFT_LAYERPCURRENT",
    "CADCRAFT_LAYERPKEEP",
    "CADCRAFT_LAYISO",
    "CECOLOR",
    "CELTSCALE",
    "CELTYPE",
    "CELWEIGHT",
    "CETRANSPARENCY",
    "CLAYER",
    "HANDSEED",
];

/// Whether the variables an object may be drawn with are the same in both headers.
fn draws_alike(a: &Header, b: &Header) -> bool {
    let drawn = |(name, _): &(&String, _)| !NOT_DRAWN.contains(&name.as_str());
    a.vars.iter().filter(drawn).eq(b.vars.iter().filter(drawn))
}

/// What an edit changed, in drawing order.
struct Changes<'a> {
    /// The objects to build: new ones and those that are not what they were.
    build: Vec<&'a Arc<Entity>>,
    /// Primitives of the old list to take out and how many objects of `build` go in their place.
    at: Vec<(Range<usize>, usize)>,
}

impl<'a> Changes<'a> {
    /// `None` when objects the two drawings share are in another order, or when `list` does not
    /// hold the objects of `before` one after the other.
    fn between(list: &DisplayList, before: &Drawing, after: &'a Drawing, relayered: &Relayered) -> Option<Self> {
        let mut out = Changes { build: Vec::new(), at: Vec::new() };
        let (mut old, mut new) = (before.model.iter().peekable(), after.model.iter().peekable());
        let mut prims = list.prims.iter().enumerate().peekable();
        // The primitives of the old object `h`, which come next.
        let mut drawn = |h| {
            let start = prims.peek().map_or(list.prims.len(), |(i, _)| *i);
            let mut end = start;
            while let Some((i, _)) = prims.next_if(|(_, p)| p.handle == h) {
                end = i + 1;
            }
            start..end
        };
        let mut next = 0;
        loop {
            match (old.peek(), new.peek()) {
                (None, None) => break,
                (Some(o), Some(n)) if Arc::ptr_eq(o, n) && !relayered.redraws(n) => {
                    next = drawn(o.handle).end;
                    old.next();
                    new.next();
                }
                (Some(o), Some(n)) if o.handle == n.handle => {
                    let gone = drawn(o.handle);
                    next = gone.end;
                    out.build.push(n);
                    out.at.push((gone, 1));
                    old.next();
                    new.next();
                }
                (Some(o), _) if !after.model.contains(o.handle) => {
                    let gone = drawn(o.handle);
                    next = gone.end;
                    out.at.push((gone, 0));
                    old.next();
                }
                (_, Some(n)) if !before.model.contains(n.handle) => {
                    out.build.push(n);
                    out.at.push((next..next, 1));
                    new.next();
                }
                _ => return None,
            }
        }
        (next == list.prims.len()).then_some(out)
    }

    /// The old primitives to replace, each with those of `fresh` (the objects of `build`) that take
    /// their place; neighbours are joined.
    fn splices(&self, fresh: &DisplayList) -> Option<Vec<Splice>> {
        let mut out: Vec<Splice> = Vec::new();
        let mut build = self.build.iter();
        let mut taken = 0;
        for (gone, n) in &self.at {
            let from = taken;
            for e in build.by_ref().take(*n) {
                taken += fresh.prims.get(taken..)?.iter().take_while(|p| p.handle == e.handle).count();
            }
            match out.last_mut() {
                Some((g, f)) if g.end == gone.start => {
                    g.end = gone.end;
                    f.end = taken;
                }
                _ => out.push((gone.clone(), from..taken)),
            }
        }
        (taken == fresh.prims.len()).then_some(out)
    }
}

/// Primitives to take out of a list, and those of another that go in their place.
type Splice = (Range<usize>, Range<usize>);

/// Where a run of primitives has its points and images. The primitives of an object, and objects
/// one after the other, have theirs in a run too.
struct Spans {
    verts: Range<usize>,
    tris: Range<usize>,
    images: Range<usize>,
}

fn is_tris(k: Kind) -> bool {
    matches!(k, Kind::Tris | Kind::Mask)
}

impl Spans {
    fn of(prims: &[DPrim]) -> Spans {
        let widen = |r: &mut Range<usize>, start: u32, len: u32| {
            let (start, end) = (start as usize, start as usize + len as usize);
            *r = if r.start == r.end { start..end } else { r.start.min(start)..r.end.max(end) };
        };
        let mut s = Spans { verts: 0..0, tris: 0..0, images: 0..0 };
        for p in prims {
            widen(if is_tris(p.kind) { &mut s.tris } else { &mut s.verts }, p.start, p.len);
            if let Kind::Image { index } = p.kind {
                widen(&mut s.images, index, 1);
            }
        }
        s
    }
    /// Where the first points (vertices, triangle corners) and image of the primitives of `list`
    /// from `at` on are, looking only for those `wanted`; the end of the array when there are none.
    fn of_next(list: &DisplayList, at: usize, wanted: [bool; 3]) -> [usize; 3] {
        let next = |wanted: bool, end: usize, start: fn(&DPrim) -> Option<u32>| {
            let found = || list.prims.iter().skip(at).find_map(start);
            if wanted { found().map_or(end, |i| i as usize) } else { end }
        };
        [
            next(wanted[0], list.verts.len(), |p| (!is_tris(p.kind)).then_some(p.start)),
            next(wanted[1], list.tris.len(), |p| is_tris(p.kind).then_some(p.start)),
            next(wanted[2], list.images.len(), |p| if let Kind::Image { index } = p.kind { Some(index) } else { None }),
        ]
    }
    /// `p`, one of these primitives, once its points and image are at `to` (starts of verts, tris
    /// and images).
    fn moved(&self, mut p: DPrim, to: [usize; 3]) -> DPrim {
        let at = |i: u32, from: &Range<usize>, to: usize| (i as usize).saturating_sub(from.start).saturating_add(to) as u32;
        p.start = if is_tris(p.kind) { at(p.start, &self.tris, to[1]) } else { at(p.start, &self.verts, to[0]) };
        if let Kind::Image { index } = &mut p.kind {
            *index = at(*index, &self.images, to[2]);
        }
        p
    }
}

/// The most replacements of another size made one by one: each moves everything after it, where
/// copying the list once moves everything.
const MAX_SHIFTS: usize = 4;

/// Replace the primitives `splices` names by those of `fresh`.
///
/// A list of a large drawing is hundreds of megabytes, so it is changed in place where it can be:
/// what takes the same room (a new colour, a move) is written over, and a few replacements of
/// another size (an object drawn, or erased) move what is after them. Only when there are more is
/// the list copied.
///
/// False, and nothing done, when the bounds would have to be found again and an image is cut: only
/// the build that drew it knows which part of it they take in.
fn apply(list: &mut DisplayList, fresh: &DisplayList, splices: Vec<Splice>) -> bool {
    let edge = Edge(list.bounds);
    let mut at_edge = false;
    let mut resized = 0;
    for (gone, new) in &splices {
        let old = Spans::of(list.prims.get(gone.clone()).unwrap_or(&[]));
        at_edge |= edge.holds_any(list.verts.get(old.verts.clone())) || edge.holds_any(list.tris.get(old.tris.clone()));
        resized += usize::from(!same_room(gone, &old, new, &Spans::of(fresh.prims.get(new.clone()).unwrap_or(&[]))));
    }
    if at_edge && list.images.iter().chain(&fresh.images).any(|i| !i.clips.is_empty()) {
        return false;
    }
    // Kept curves are not moved along with the points here: the points say the shape.
    list.curves.clear();
    if resized > MAX_SHIFTS {
        *list = copied(list, fresh, &splices);
    } else {
        // From the last to the first, so that what is still to do stays where it was.
        for (gone, new) in splices.into_iter().rev() {
            replace(list, gone, fresh, new);
        }
    }
    // The bounds shrink only when something at their edge goes.
    list.bounds = if at_edge { bounds(list) } else { list.bounds.union(&fresh.bounds) };
    true
}

fn same_room(gone: &Range<usize>, old: &Spans, new: &Range<usize>, from: &Spans) -> bool {
    [(gone, new), (&old.verts, &from.verts), (&old.tris, &from.tris), (&old.images, &from.images)].iter().all(|(a, b)| a.len() == b.len())
}

/// Bounds, asked what lies on them.
struct Edge(Bounds2);

impl Edge {
    fn holds_any(&self, points: Option<&[Vec2]>) -> bool {
        let b = self.0;
        points.unwrap_or(&[]).iter().any(|q| q.x <= b.min.x || q.y <= b.min.y || q.x >= b.max.x || q.y >= b.max.y)
    }
}

/// Put primitives `new` of `fresh` in place of primitives `gone` of `list`, moving what is after
/// them when they take other room.
fn replace(list: &mut DisplayList, gone: Range<usize>, fresh: &DisplayList, new: Range<usize>) {
    let (Some(old), Some(prims)) = (list.prims.get(gone.clone()), fresh.prims.get(new.clone())) else { return };
    let (mut to, from) = (Spans::of(old), Spans::of(prims));
    let same = same_room(&gone, &to, &new, &from);
    // Points where there were none of their kind go before those of the next object that has some.
    let into_none = |to: &Range<usize>, from: &Range<usize>| to.len() < from.len().min(1);
    let wanted = [into_none(&to.verts, &from.verts), into_none(&to.tris, &from.tris), into_none(&to.images, &from.images)];
    let next = Spans::of_next(list, gone.end, wanted);
    for (range, at) in [&mut to.verts, &mut to.tris, &mut to.images].into_iter().zip(next) {
        if range.start == range.end {
            *range = at..at;
        }
    }
    let starts = [to.verts.start, to.tris.start, to.images.start];
    if !same {
        let shift = |i: &mut u32, old: &Range<usize>, new: &Range<usize>| *i = (*i as usize + new.len()).saturating_sub(old.len()) as u32;
        for p in list.prims.iter_mut().skip(gone.end) {
            if is_tris(p.kind) {
                shift(&mut p.start, &to.tris, &from.tris)
            } else {
                shift(&mut p.start, &to.verts, &from.verts)
            }
            if let Kind::Image { index } = &mut p.kind {
                shift(index, &to.images, &from.images);
            }
        }
    }
    list.prims.splice(gone, prims.iter().map(|p| from.moved(*p, starts)));
    list.verts.splice(to.verts, fresh.verts.get(from.verts).unwrap_or(&[]).iter().copied());
    list.tris.splice(to.tris, fresh.tris.get(from.tris).unwrap_or(&[]).iter().copied());
    list.images.splice(to.images, fresh.images.get(from.images).unwrap_or(&[]).iter().cloned());
}

/// `list` with the primitives `splices` names replaced by those of `fresh`, copied.
fn copied(list: &DisplayList, fresh: &DisplayList, splices: &[Splice]) -> DisplayList {
    let mut out = DisplayList {
        prims: Vec::with_capacity(list.prims.len() + fresh.prims.len()),
        verts: Vec::with_capacity(list.verts.len() + fresh.verts.len()),
        tris: Vec::with_capacity(list.tris.len() + fresh.tris.len()),
        bounds: list.bounds,
        truncated: list.truncated,
        left_out: list.left_out,
        ..DisplayList::default()
    };
    let mut from = 0;
    for (gone, new) in splices {
        copy(&mut out, list, from..gone.start);
        copy(&mut out, fresh, new.clone());
        from = gone.end;
    }
    copy(&mut out, list, from..list.prims.len());
    out
}

/// Append primitives `range` of `src` with the points and images they are drawn with.
fn copy(dst: &mut DisplayList, src: &DisplayList, range: Range<usize>) {
    let Some(prims) = src.prims.get(range) else { return };
    let from = Spans::of(prims);
    let to = [dst.verts.len(), dst.tris.len(), dst.images.len()];
    dst.prims.extend(prims.iter().map(|p| from.moved(*p, to)));
    dst.verts.extend_from_slice(src.verts.get(from.verts).unwrap_or(&[]));
    dst.tris.extend_from_slice(src.tris.get(from.tris).unwrap_or(&[]));
    dst.images.extend_from_slice(src.images.get(from.images).unwrap_or(&[]));
}

/// The bounds of what `list` draws. An infinite line has none (its points are a base and a
/// direction).
fn bounds(list: &DisplayList) -> Bounds2 {
    let mut b = Bounds2::EMPTY;
    if list.prims.iter().any(|p| matches!(p.kind, Kind::Infinite { .. })) {
        for p in list.prims.iter().filter(|p| !matches!(p.kind, Kind::Infinite { .. })) {
            list.points(p).iter().for_each(|q| b.add(*q));
        }
    } else {
        list.verts.iter().chain(&list.tris).for_each(|q| b.add(*q));
    }
    b
}

#[cfg(test)]
mod kept_curves {
    use std::sync::Arc;

    use cadcraft_doc::{Common, Drawing, EntityKind, Raster, Space};
    use cadcraft_geom::{Vec2, Vec3};

    use super::apply;
    use crate::{DImage, DisplayList, Options, Tone, build};

    /// A declined update leaves the list as it was, its curves too; one that is made drops them.
    #[test]
    fn only_an_update_that_is_made_drops_the_curves() {
        let mut d = Drawing::new_metric();
        let circle = EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::ZERO, radius: 10.0 });
        d.add(&Space::Model, Common::default(), circle).unwrap();
        let mut list = build(&d, &Space::Model, &Options { curves: true, ..Options::default() });
        assert!(!list.curves.is_empty());
        // The circle is on the bounds: taking it out with a cut image in the list is declined.
        list.images.push(DImage {
            raster: Arc::new(Raster::new(1, 1, vec![0; 4]).unwrap()),
            origin: Vec2::ZERO,
            right: Vec2::new(1.0, 0.0),
            down: Vec2::new(0.0, -1.0),
            clips: vec![vec![Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]],
            fade: 0,
            tone: Tone::default(),
            object: Default::default(),
        });
        let gone = vec![(0..list.prims.len(), 0..0)];
        assert!(!apply(&mut list, &DisplayList::default(), gone.clone()));
        assert!(!list.curves.is_empty());
        list.images.clear();
        assert!(apply(&mut list, &DisplayList::default(), gone));
        assert!(list.curves.is_empty());
    }
}
