use super::blocks::table_size;
use super::common::{
    attrib_common, background_tags, common, common_x, contents_tags, dim_xdata, dstyle_xdata, layer_and_props, multiline_tags, oblique_52, text_tags,
};
use super::ctx::Ctx;
use super::layout::paper_view;
use super::{
    Attrib, Bounds2, Color, Common, DimKind, Drawing, Entity, EntityKind, Gradient, Handle, HashMap, Hatch, Leader, MLeader, Point, Vec2, Vec3,
    Version, W, dxf_ext,
};

/// The persistent reactors of boundary objects: each source object of an associative hatch in
/// the same space or block → the hatches it bounds (AutoCAD links the two both ways; without the
/// reactor the hatch no longer follows its boundary there).
pub(super) fn hatch_reactors(d: &Drawing) -> HashMap<Handle, Vec<String>> {
    let mut out: HashMap<Handle, Vec<String>> = HashMap::new();
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    for st in stores {
        for e in st.iter() {
            let EntityKind::Hatch(h) = &e.kind else { continue };
            if !h.associative {
                continue;
            }
            for s in h.loops.iter().flat_map(|l| &l.sources) {
                if *s != e.handle && st.contains(*s) {
                    let r = out.entry(*s).or_default();
                    let own = e.handle.hex();
                    if !r.contains(&own) {
                        r.push(own);
                    }
                }
            }
        }
    }
    out
}

/// A polyface mesh as one POLYLINE record: the vertices (flags 64 | 128), then one face record
/// (128) per face that names them (the others draw nothing and are dropped, as on read). Counts
/// and indices are 16-bit groups (71–74), and no index is above the vertex count: a mesh too large
/// for them is written as its 3D faces rather than with numbers cut short.
/// Two numbers with the same bits: unlike `==`, -0.0 differs from 0.0 and a NaN equals itself.
fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
}

fn same2(a: (f64, f64), b: (f64, f64)) -> bool {
    same(a.0, b.0) && same(a.1, b.1)
}

/// Whether a DWG's fit data would make the open spline `s` a closed one. Fit data in a DWG is the
/// fit points and the end tangents, with no mark of open or closed: the DWG bridge, like the files
/// of other programs it reads, takes a list of three points or more that ends with its first point,
/// exactly, for a closed spline's. So such a spline is saved by its control points instead.
pub(super) fn dwg_fit_reads_closed(s: &cadcraft_geom::Spline) -> bool {
    !s.closed && s.fit.len() >= 3 && s.fit.first() == s.fit.last()
}

/// The fit points of `s` as the file holds them. A DWG keeps a spline's fit data or its control
/// points, not both: one that [`dwg_fit_reads_closed`] goes to the DWG bridge without its fit data,
/// so the DWG keeps its control points and with them its curve.
fn written_fit(s: &cadcraft_geom::Spline, bridge: bool) -> &[Vec2] {
    if bridge && dwg_fit_reads_closed(s) { &[] } else { &s.fit }
}

/// The note of [`super::dwg_notes`] on the splines a DWG keeps without their fit points
/// ([`dwg_fit_reads_closed`]). Counted in what the writer saves: the drawing as before a block edit
/// in progress, without the contents of xrefs ([`crate::dxf_xref::saved_view`]) and without the
/// dimension blocks that nothing uses, which are not written. A block that a dimension is still
/// written with ([`super::blocks::DimBlockPlan::reuse`]) is saved as it was read, and counts.
pub(super) fn dwg_fit_note(d: &Drawing) -> Option<String> {
    let committed = d.committed();
    let d: &Drawing = &committed;
    let open = |e: &&Entity| matches!(&e.kind, EntityKind::Spline(s) if dwg_fit_reads_closed(s));
    let plan = super::blocks::dim_block_plan(d);
    let with_a_dimension: std::collections::HashSet<String> = plan.reuse.values().map(|b| b.name.to_ascii_uppercase()).collect();
    let written = |name: &str| !plan.skip.contains(name) || with_a_dimension.contains(name);
    let saved = d.blocks.values().filter(|b| b.xref_path.is_none() && !crate::dxf_xref::dependent(&b.name) && written(&b.name.to_ascii_uppercase()));
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(saved.map(|b| &b.entities));
    match spaces.flat_map(|space| space.iter().map(|e| e.as_ref())).filter(open).count() {
        0 => None,
        1 => Some(
            "DWG: the fit points of 1 open spline that ends where it starts were not saved, as fit points in a DWG cannot say that such a spline is open. Its curve is the same. Save the drawing as DXF to keep its fit points."
                .into(),
        ),
        n => Some(format!(
            "DWG: the fit points of {n} open splines that end where they start were not saved, as fit points in a DWG cannot say that such a spline is open. Their curves are the same. Save the drawing as DXF to keep their fit points."
        )),
    }
}

fn polyface(w: &mut W, d: &Drawing, e: &Entity, m: &cadcraft_doc::PolyfaceMesh, owner: &str, paper: bool, cx: &Ctx) {
    let faces: Vec<&[i32; 4]> = m.faces.iter().filter(|f| m.face3d(f).is_some()).collect();
    let max = usize::try_from(i16::MAX).unwrap_or(usize::MAX);
    if m.vertices.len() > max || faces.len() > max {
        for (i, f) in m.faces3d().into_iter().enumerate() {
            let handle = if i == 0 { e.handle } else { Handle(w.next_handle()) };
            let face = Entity { handle, common: e.common.clone(), kind: EntityKind::Face3d(f) };
            entity(w, d, &face, owner, paper, cx);
        }
        return;
    }
    w.s(0, "POLYLINE");
    common(w, e, owner, paper, "AcDbPolyFaceMesh");
    w.i(66, 1);
    w.p(10, Vec3::ZERO);
    w.i(70, 64);
    w.i(71, m.vertices.len() as i64);
    w.i(72, faces.len() as i64);
    for q in &m.vertices {
        let vh = w.h();
        w.s(0, "VERTEX");
        w.s(5, vh);
        w.s(330, e.handle.hex());
        w.s(100, "AcDbEntity");
        w.s(8, &e.common.layer);
        w.s(100, "AcDbVertex");
        w.s(100, "AcDbPolyFaceMeshVertex");
        w.p(10, *q);
        w.i(70, 192);
    }
    for f in faces {
        let vh = w.h();
        w.s(0, "VERTEX");
        w.s(5, vh);
        w.s(330, e.handle.hex());
        w.s(100, "AcDbEntity");
        w.s(8, &e.common.layer);
        w.s(100, "AcDbFaceRecord");
        w.p(10, Vec3::ZERO);
        w.i(70, 128);
        for (code, ix) in [71, 72, 73, 74].into_iter().zip(f) {
            if *ix != 0 {
                w.i(code, i64::from(*ix));
            }
        }
    }
    let sh = w.h();
    w.s(0, "SEQEND");
    w.s(5, sh);
    w.s(330, e.handle.hex());
    w.s(100, "AcDbEntity");
    w.s(8, &e.common.layer);
}

pub(super) fn entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    write_basic_entity(w, d, e, owner, paper, cx);
    write_text_entity(w, d, e, owner, paper, cx);
    write_insert_entity(w, d, e, owner, paper, cx);
    write_dimension_entity(w, d, e, owner, paper, cx);
    write_table_entity(w, d, e, owner, paper, cx);
    write_annotations_entity(w, d, e, owner, paper, cx);
    write_hatch_entity(w, d, e, owner, paper, cx);
    write_viewport_entity(w, d, e, owner, paper, cx);
    write_wipeout_entity(w, d, e, owner, paper, cx);
    write_other_entity(w, d, e, owner, paper, cx);
}

fn write_basic_entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    match &e.kind {
        EntityKind::Line(l) => {
            w.s(0, "LINE");
            common(w, e, owner, paper, "AcDbLine");
            // Along the normal written with it (210 below), as read.
            if e.common.thickness != 0.0 {
                w.f(39, e.common.thickness);
            }
            w.p(10, l.a);
            w.p(11, l.b);
            extrusion(w, e);
        }
        EntityKind::Point(p) => {
            w.s(0, "POINT");
            common(w, e, owner, paper, "AcDbPoint");
            w.p(10, p.p);
            let n = plane_normal(e);
            plane_thickness(w, e, n);
            write_plane_normal(w, e, n);
            if p.angle != 0.0 {
                w.f(50, p.angle.to_degrees());
            }
        }
        EntityKind::Circle(c) => {
            w.s(0, "CIRCLE");
            common(w, e, owner, paper, "AcDbCircle");
            let n = plane_normal(e);
            plane_thickness(w, e, n);
            w.p(10, n.map_or(c.center, |n| to_ocs(n, c.center)));
            w.f(40, c.radius);
            write_plane_normal(w, e, n);
        }
        EntityKind::Arc(a) => {
            w.s(0, "ARC");
            common(w, e, owner, paper, "AcDbCircle");
            write_arc_body(w, e, a);
        }
        EntityKind::Ellipse(el) => {
            w.s(0, "ELLIPSE");
            common(w, e, owner, paper, "AcDbEllipse");
            w.p(10, el.center);
            w.p(11, el.major);
            // An axis along the normal is no ellipse of that plane (a rotated flat one that kept the
            // normal of a plane it left): written in world form, as before.
            let n = plane_normal(e).filter(|&n| perpendicular(n, el.major));
            write_plane_normal(w, e, n);
            w.f(40, el.ratio);
            let (start, end) = ellipse_params(n, el.start, el.end);
            w.f(41, start);
            w.f(42, end);
        }
        EntityKind::LwPolyline(p) => {
            w.s(0, "LWPOLYLINE");
            common(w, e, owner, paper, "AcDbPolyline");
            w.i(90, p.vertices.len() as i64);
            w.i(70, i64::from(p.closed) | if p.plinegen { 128 } else { 0 });
            if p.const_width > 0.0 {
                w.f(43, p.const_width);
            }
            // The elevation runs along the polyline's normal, which isn't written: one facing down
            // Z is at the elevation's negative. That is exact for a normal of 0,0,-1 only; a tilted
            // one pointing partly down is flipped the same way (the reader brings tilted polylines
            // into plan with normal Z, so only other sources make one).
            let elevation = if e.common.extrusion.z < 0.0 { -p.elevation } else { p.elevation };
            if elevation != 0.0 {
                w.f(38, elevation);
            }
            thickness(w, e);
            // The vertex identifiers the file gave the polyline (DXF 2010 and later), while its
            // vertices are where they were read: geometric constraints name its segments by them.
            let kept = d.foreign.entities.get(&e.handle).map(|x| x.vertex_ids.as_slice()).filter(|_| cx.target >= Version::R2010);
            let ids = kept.and_then(|kept| cadcraft_doc::foreign::vertex_ids_for(kept, p.vertices.iter().map(|v| (v.p.x, v.p.y))));
            for (i, v) in p.vertices.iter().enumerate() {
                w.p2(10, v.p);
                if v.start_width != 0.0 || v.end_width != 0.0 {
                    w.f(40, v.start_width);
                    w.f(41, v.end_width);
                }
                if v.bulge != 0.0 {
                    w.f(42, v.bulge);
                }
                if let Some(id) = ids.as_ref().and_then(|ids| ids.get(i)).filter(|id| **id != 0) {
                    w.i(91, i64::from(*id));
                }
            }
        }
        EntityKind::MLine(m) => {
            w.s(0, "MLINE");
            common(w, e, owner, paper, "AcDbMline");
            w.t.extend(crate::dxf_mline::entity_tags(m, &cx.mlines.handle(&m.style)));
        }
        EntityKind::Polyline3d(p) => {
            w.s(0, "POLYLINE");
            common(w, e, owner, paper, "AcDb3dPolyline");
            w.i(66, 1);
            w.p(10, Vec3::ZERO);
            thickness(w, e);
            w.i(70, 8 | i64::from(p.closed));
            for q in &p.points {
                let vh = w.h();
                w.s(0, "VERTEX");
                w.s(5, vh);
                w.s(330, e.handle.hex());
                w.s(100, "AcDbEntity");
                w.s(8, &e.common.layer);
                w.s(100, "AcDbVertex");
                w.s(100, "AcDb3dPolylineVertex");
                w.p(10, *q);
                w.i(70, 32);
            }
            let sh = w.h();
            w.s(0, "SEQEND");
            w.s(5, sh);
            w.s(330, e.handle.hex());
            w.s(100, "AcDbEntity");
            w.s(8, &e.common.layer);
        }
        EntityKind::PolyfaceMesh(m) => polyface(w, d, e, m, owner, paper, cx),
        EntityKind::Spline(s) => {
            w.s(0, "SPLINE");
            common(w, e, owner, paper, "AcDbSpline");
            let fit = written_fit(s, cx.bridge);
            // A fit spline's square-root (64) or uniform (128) knot spacing: a DWG keeps fit data
            // without knots, so the DWG writer stores it from here (chord, 0, is its default).
            let spacing = match s.fit_opts.knots {
                _ if fit.is_empty() => 0,
                cadcraft_geom::KnotParam::Chord => 0,
                cadcraft_geom::KnotParam::SqrtChord => 64,
                cadcraft_geom::KnotParam::Uniform => 128,
            };
            let flags = 8 | i64::from(s.closed) | if s.is_periodic() { 2 } else { 0 } | if s.weights.is_empty() { 0 } else { 4 } | spacing;
            // AutoCAD 2024 rebuilds a spline with fit data from its fit points and end tangents,
            // whatever its flags say. A closed one starts at its first fit point, has it again at
            // the end and its tangent where it closes at both ends: without the point AutoCAD
            // opens it, and without the tangents its ends are free. A closed spline without a
            // stored tangent (periodic knots, a fit tolerance, a kink where it closes) gives the
            // curve's own. The reader drops one closing point, so it goes after a list that ends
            // with the first point already (a kink where it closes) too; only three points ending
            // so, which the reader keeps as they are, go without it.
            let ends_at_first = fit.first().zip(fit.last()).is_some_and(|(a, b)| a.near(*b, 1e-12));
            let closing = s.closed && fit.len() > 2 && !(fit.len() == 3 && ends_at_first);
            w.i(70, flags);
            w.i(71, s.degree as i64);
            w.i(72, s.knots.len() as i64);
            w.i(73, s.control.len() as i64);
            w.i(74, (fit.len() + usize::from(closing)) as i64);
            w.f(42, 1e-10);
            w.f(43, 1e-10);
            // Fit data: tolerance and end tangents (the knot spacing is in group 70).
            if !fit.is_empty() {
                w.f(44, s.fit_opts.tolerance);
                let (lo, hi) = s.domain();
                let seam = |t: f64| Some(s.unit_tangent(t)).filter(|d| *d != Vec2::ZERO);
                let (t0, t1) = (s.fit_opts.start_tangent, s.fit_opts.end_tangent);
                let (t0, t1) = if s.closed { (t0.or_else(|| seam(lo)), t1.or_else(|| seam(hi))) } else { (t0, t1) };
                if let Some(t) = t0 {
                    w.p(12, t.to3(0.0));
                }
                if let Some(t) = t1 {
                    w.p(13, t.to3(0.0));
                }
            }
            for k in &s.knots {
                w.f(40, *k);
            }
            for (i, c) in s.control.iter().enumerate() {
                w.p(10, c.to3(0.0));
                if let Some(wt) = s.weights.get(i) {
                    w.f(41, *wt);
                }
            }
            for f in fit.iter().chain(fit.first().filter(|_| closing)) {
                w.p(11, f.to3(0.0));
            }
        }
        EntityKind::Helix(h) => {
            // A cubic spline through points on the helix, then the helix data (DXF Reference).
            w.s(0, "HELIX");
            common(w, e, owner, paper, "AcDbSpline");
            let (s, z) = h.spline3();
            w.i(70, 0);
            w.i(71, s.degree as i64);
            w.i(72, s.knots.len() as i64);
            w.i(73, s.control.len() as i64);
            w.i(74, 0);
            w.f(42, 1e-10);
            w.f(43, 1e-10);
            for k in &s.knots {
                w.f(40, *k);
            }
            for (c, z) in s.control.iter().zip(&z) {
                w.p(10, c.to3(*z));
            }
            w.s(100, "AcDbHelix");
            w.i(90, 29);
            w.i(91, 63);
            w.p(10, h.center);
            w.p(11, h.start_point());
            w.p(12, Vec3::Z);
            w.f(40, h.base_radius);
            w.f(41, h.turns);
            w.f(42, h.turn_height());
            w.i(290, i64::from(h.ccw));
            w.i(280, h.constrain.to_dxf());
        }
        EntityKind::Ray(r) | EntityKind::XLine(r) => {
            let ray = matches!(e.kind, EntityKind::Ray(_));
            w.s(0, if ray { "RAY" } else { "XLINE" });
            common(w, e, owner, paper, if ray { "AcDbRay" } else { "AcDbXline" });
            w.p(10, r.base);
            w.p(11, r.dir);
        }
        _ => {}
    }
}

fn write_text_entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    match &e.kind {
        EntityKind::Text(t) => {
            let scaled = cx.at_default(e);
            let t = match scaled.as_ref().map(|s| &s.kind) {
                Some(EntityKind::Text(s)) => s,
                _ => t,
            };
            w.s(0, "TEXT");
            common(w, e, owner, paper, "AcDbText");
            thickness(w, e);
            text_tags(w, d, t, None, None, (e.handle, 0), e.common.matches_layout_orientation());
            cx.anno_xdata(w, e);
        }
        // Closed polylines, one per loop (`dxf_region`): REGION's own data is ACIS.
        EntityKind::Region(r) => {
            for (i, tags) in crate::dxf_region::polylines(r).into_iter().enumerate() {
                w.s(0, "LWPOLYLINE");
                if i == 0 {
                    common(w, e, owner, paper, "AcDbPolyline");
                } else {
                    // The other loops get handles of their own (only the handle and properties are written).
                    let h = Handle::parse_hex(&w.h()).unwrap_or(e.handle);
                    let part = Entity { handle: h, common: e.common.clone(), kind: EntityKind::Point(Point { p: Vec3::ZERO, angle: 0.0 }) };
                    common(w, &part, owner, paper, "AcDbPolyline");
                }
                w.t.extend(tags);
            }
        }
        EntityKind::AttDef(a) => {
            w.s(0, "ATTDEF");
            common(w, e, owner, paper, "AcDbText");
            text_tags(w, d, &a.text, Some((a, cx.target)), Some(&a.prompt), (e.handle, 0), false);
            if cx.target >= Version::R2007 {
                multiline_tags(w, a, true);
            }
        }
        EntityKind::MText(t) => {
            let scaled = cx.at_default(e);
            let t = match scaled.as_ref().map(|s| &s.kind) {
                Some(EntityKind::MText(s)) => s,
                _ => t,
            };
            w.s(0, "MTEXT");
            common(w, e, owner, paper, "AcDbMText");
            w.p(10, t.insert);
            w.f(40, t.height);
            w.f(41, t.width);
            // The defined height (46) and extents (42, 43) the file gave, while the text, style
            // and size are as read (#4182).
            let kept = d.foreign.kept.get(&e.handle);
            let sized: &[(usize, Vec<cadcraft_doc::RawTag>)] = kept
                .filter(|k| k.fingerprint == crate::dxf_kept::mtext_fingerprint(t, d.text_styles.by_name(&t.style)))
                .map_or(&[], |k| k.parts.as_slice());
            let sized_tags = sized.iter().flat_map(|(_, g)| g.iter());
            // Not with columns: the embedded object's form (2018) writes the entity's 46 itself,
            // and the older column groups have none. Nor to a version older than the file's.
            let height_fits = t.columns.is_none() && crate::dxf_kept::fits_target(d.foreign.kept_version.as_deref(), cx.target);
            w.t.extend(sized_tags.clone().filter(|g| g.code == 46 && height_fits).map(crate::dxf_raw::tag));
            w.i(71, i64::from(t.attach));
            // Drawing direction (1 left to right, 3 top to bottom), as the file gave it; else 5,
            // by style.
            let direction = kept.and_then(|k| k.always.iter().find(|g| g.code == 72)).and_then(|g| g.value.trim().parse::<i64>().ok());
            w.i(72, direction.unwrap_or(5));
            contents_tags(w, &t.contents);
            w.s(7, &t.style);
            w.t.extend(sized_tags.filter(|g| g.code != 46).map(crate::dxf_raw::tag));
            if t.rotation != 0.0 {
                w.f(50, t.rotation.to_degrees());
            }
            // Line spacing style: 1 = at least, 2 = exactly.
            w.i(73, if t.line_spacing_exact { 2 } else { 1 });
            w.f(44, t.line_spacing);
            // Before the column tags (75/101), where the reader stops.
            background_tags(w, t);
            let embedded = cx.target >= Version::R2018 && !cx.legacy_columns;
            if let Some(c) = t.columns.as_ref().filter(|c| cx.bridge && !embedded && c.heights.is_empty()) {
                // The height all columns have: the DWG writer takes it from here only. With an
                // embedded object it is among the column tags.
                w.f(46, c.height);
            }
            w.t.extend(crate::dxf_read::mtext_dxf::column_tags(t, embedded));
            if cx.target < Version::R2018 {
                w.xdata(crate::dxf_read::mtext_dxf::columns_xdata(t));
            }
            cx.anno_xdata(w, e);
            if cx.linked_texts.contains(&e.handle) {
                w.xdata(crate::dxf_read::mtext_dxf::own_width_xdata());
            }
        }
        _ => {}
    }
}

fn write_insert_entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    if let EntityKind::Insert(i) = &e.kind {
        w.s(0, "INSERT");
        // A reference repeated in rows or columns (MINSERT, groups 70/71) is an AcDbMInsertBlock;
        // readers that go by the marker draw only the first copy of an AcDbBlockReference.
        let array = i.cols > 1 || i.rows > 1;
        common(w, e, owner, paper, if array { "AcDbMInsertBlock" } else { "AcDbBlockReference" });
        if !i.attribs.is_empty() {
            w.i(66, 1);
        }
        w.s(2, cx.block_renames.get(&i.block.to_ascii_uppercase()).map(|s| s.as_str()).unwrap_or(&i.block));
        w.p(10, i.insert);
        w.f(41, i.scale.x);
        w.f(42, i.scale.y);
        w.f(43, i.scale.z);
        w.f(50, i.rotation.to_degrees());
        if array {
            w.i(70, i64::from(i.cols));
            w.i(71, i64::from(i.rows));
            w.f(44, i.col_spacing);
            w.f(45, i.row_spacing);
        }
        // A reference in a tilted plane is kept as read, in that plane's coordinates (the reader
        // leaves it so): only its normal is written. Not when it has attributes: their text would
        // not follow it into the plane.
        write_plane_normal(w, e, plane_normal(e).filter(|_| i.attribs.is_empty()));
        if !i.attribs.is_empty() {
            // The block's definitions by tag, gathered once for all the attributes (#1923).
            let defs = d.block(&i.block).map(|b| b.attdefs_by_tag()).unwrap_or_default();
            for (index, a) in i.attribs.iter().enumerate() {
                let base = defs.get(&cadcraft_doc::TagKey(&a.tag)).map(|de| &de.common);
                attrib_record(w, d, e, index, a, base, cx);
            }
            seqend_record(w, e);
        }
    }
}

/// One ATTRIB record of the block reference `e`, for its attribute `a` (as written after its
/// INSERT): its handle is a new one, its owner the reference's.
pub(super) fn attrib_record(w: &mut W, d: &Drawing, e: &Entity, index: usize, a: &Attrib, base: Option<&Common>, cx: &Ctx) {
    let ah = w.h();
    w.s(0, "ATTRIB");
    w.s(5, ah);
    w.s(330, e.handle.hex());
    w.s(100, "AcDbEntity");
    let (c, base) = attrib_common(e, a, base);
    layer_and_props(w, &c, Some(&base));
    // Hidden with its definition (a dynamic block's visibility state hides it), or by its own
    // hidden mode (group 60).
    if !base.visible || a.modes.hidden {
        w.i(60, 1);
    }
    w.s(100, "AcDbText");
    text_tags(w, d, &a.text, Some((a, cx.target)), None, (e.handle, index), false);
    if cx.target >= Version::R2007 {
        multiline_tags(w, a, false);
    }
}

/// The SEQEND record that ends a block reference's attributes (written after its last ATTRIB).
pub(super) fn seqend_record(w: &mut W, e: &Entity) {
    let sh = w.h();
    w.s(0, "SEQEND");
    w.s(5, sh);
    w.s(330, e.handle.hex());
    w.s(100, "AcDbEntity");
    w.s(8, &e.common.layer);
}

fn write_dimension_entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    if let EntityKind::Dimension(dm) = &e.kind {
        w.s(0, "DIMENSION");
        common_x(w, e, owner, paper, "AcDbDimension", cx.assoc.get(&e.handle));
        // What a negative DIMLFAC does follows the dimension's own space, as in its *D block;
        // `paper` is false for the entities of later layouts, written inside their blocks.
        let in_paper = d.space_of(e.handle).is_some_and(|s| s.is_paper());
        let bname = cx.dim_blocks.get(&e.handle).cloned().or_else(|| dm.block.clone()).unwrap_or_default();
        w.s(2, bname);
        w.p(10, dm.defpt);
        let style = d.dim_style(&dm.style).cloned().unwrap_or_default();
        // An annotative dimension's text is where its default scale puts it.
        let scaled = cx.at_default(e);
        let at = match scaled.as_ref().map(|s| &s.kind) {
            Some(EntityKind::Dimension(s)) => s,
            _ => dm,
        };
        // Measured in the dimension's space, as its regenerated block is (a negative DIMLFAC
        // scales the text in paper space only).
        let font = cadcraft_render::DimText { width_factor: 1.0, ..Default::default() };
        let g = cadcraft_render::dimension_geometry_in(at, &style, d.header.f64("DIMSCALE", 1.0), &font, in_paper);
        // The text midpoint: where the user put it, or, for a dimension unchanged since it was
        // read (its block written as read), where the file had it, which is where that block
        // draws the text; otherwise where the regenerated block puts it.
        let as_read = cx.dim_blocks_as_read.contains(&e.handle) && dm.text_mid.is_finite();
        w.p(11, if dm.user_text_pos || as_read { dm.text_mid } else { g.text_pos.to3(0.0) });
        // Group 12: a block read from a file keeps the dimension's moved-by offset (AutoCAD
        // draws the block translated by it); regenerated geometry already sits where the
        // definition points place it, so it writes no offset.
        if dm.block.is_some() && dm.insertion_point != Vec3::ZERO {
            w.p(12, dm.insertion_point);
        }
        let ty: i64 = match dm.kind {
            DimKind::Linear { .. } => 0,
            DimKind::Aligned => 1,
            DimKind::Angular => 2,
            DimKind::Diameter => 3,
            DimKind::Radius => 4,
            DimKind::Angular3P => 5,
            DimKind::Ordinate { x_type, .. } => 6 | if x_type { 64 } else { 0 },
            // Written as aligned, marked by CADCraft xdata (see `dim_xdata`).
            DimKind::ArcLength => 1,
        };
        w.i(70, ty | 32 | if dm.user_text_pos { 128 } else { 0 });
        // The actual measurement (read-only in DXF): AutoLISP's entget shows it. Linear
        // measurements carry DIMLFAC; angles are radians. A negative factor means 1.0 in model
        // space and its absolute value in paper space (Autodesk's model/paper-space rule). A
        // dimension unchanged since it was read keeps the file's value (what its block shows); a
        // file that left it at 0 gets it computed.
        let measurement = dm.with_factor(g.measurement, &style, in_paper);
        w.f(42, if as_read && dm.measurement != 0.0 && dm.measurement.is_finite() { dm.measurement } else { measurement });
        if !dm.text.is_empty() {
            w.s(1, crate::dxf_read::mtext_dxf::encode_line(&dm.text));
        }
        w.s(3, &dm.style);
        if dm.text_rotation != 0.0 {
            w.f(53, dm.text_rotation.to_degrees());
        }
        // Minus the direction of the UCS X axis an ordinate is measured along.
        if let DimKind::Ordinate { rotation, .. } = dm.kind
            && rotation != 0.0
        {
            w.f(51, -rotation.to_degrees());
        }
        match dm.kind {
            DimKind::Linear { rotation } => {
                w.s(100, "AcDbAlignedDimension");
                w.p(13, dm.p13);
                w.p(14, dm.p14);
                w.f(50, rotation.to_degrees());
                oblique_52(w, dm, rotation);
                w.s(100, "AcDbRotatedDimension");
            }
            DimKind::Aligned | DimKind::ArcLength => {
                w.s(100, "AcDbAlignedDimension");
                w.p(13, dm.p13);
                w.p(14, dm.p14);
                if matches!(dm.kind, DimKind::Aligned) {
                    oblique_52(w, dm, (dm.p14.xy() - dm.p13.xy()).angle());
                }
            }
            DimKind::Radius => {
                w.s(100, "AcDbRadialDimension");
                w.p(15, dm.p15);
                w.f(40, 0.0);
            }
            DimKind::Diameter => {
                w.s(100, "AcDbDiametricDimension");
                w.p(15, dm.p15);
                w.f(40, 0.0);
            }
            DimKind::Angular => {
                w.s(100, "AcDb2LineAngularDimension");
                w.p(13, dm.p13);
                w.p(14, dm.p14);
                w.p(15, dm.p15);
                w.p(16, dm.p16);
            }
            DimKind::Angular3P => {
                w.s(100, "AcDb3PointAngularDimension");
                w.p(13, dm.p13);
                w.p(14, dm.p14);
                w.p(15, dm.p15);
            }
            DimKind::Ordinate { .. } => {
                w.s(100, "AcDbOrdinateDimension");
                w.p(13, dm.p13);
                w.p(14, dm.p14);
            }
        }
        dim_xdata(w, dm, cx);
        cx.anno_xdata(w, e);
    }
}

fn write_table_entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    if let EntityKind::Table(t) = &e.kind {
        // Tables without a generated block (none expected) are not written.
        let Some((bname, brh)) = cx.tables.get(&e.handle) else { return };
        w.s(0, "ACAD_TABLE");
        common(w, e, owner, paper, "AcDbBlockReference");
        w.s(2, bname);
        w.p(10, t.insert);
        w.s(100, "AcDbTable");
        if let Some(k) = cx.kept_table(d, e, t) {
            // As read, but for the handles of the style and the block, which are this file's.
            let in_cells = (cx.bridge && cx.target >= Version::R2010).then(|| crate::dxf_table::with_cell_text_heights(&k.groups, t));
            for g in in_cells.as_ref().unwrap_or(&k.groups) {
                match g.code {
                    342 => w.s(342, cx.table_style(&t.style)),
                    343 => w.s(343, brh),
                    _ => w.s(g.code, &g.value),
                }
            }
            return;
        }
        w.i(280, 0);
        w.s(342, cx.table_style(&t.style));
        w.s(343, brh);
        w.p(11, Vec3::new(1.0, 0.0, 0.0));
        w.i(90, 0);
        let (rows, cols) = table_size(t);
        w.i(91, rows as i64);
        w.i(92, cols as i64);
        for c in [93, 94, 95, 96] {
            w.i(c, 0);
        }
        for h in t.row_heights.iter().take(rows) {
            w.f(141, *h);
        }
        for c in t.col_widths.iter().take(cols) {
            w.f(142, *c);
        }
        let cov = cadcraft_render::table_covered(t);
        let span = |v: u32| i64::from(v.min(i16::MAX as u32));
        for r in 0..rows {
            for c in 0..cols {
                let cell = t.cells.get(r).and_then(|x| x.get(c));
                let covered = cov.get(r).and_then(|x| x.get(c)).copied().unwrap_or(false);
                let merge = cell.and_then(|x| x.merged).filter(|&(a, b)| a >= 1 && b >= 1 && (a, b) != (1, 1));
                w.i(171, 1);
                w.i(172, 0);
                w.i(173, i64::from(covered || (!cx.modern_table_values && merge.is_some())));
                w.i(174, 0);
                let (rs, cs) = if covered { (0, 0) } else { merge.map(|(a, b)| (span(a), span(b))).unwrap_or((1, 1)) };
                w.i(175, cs);
                w.i(176, rs);
                w.i(91, 0);
                if cx.modern_table_values {
                    w.i(92, 0);
                }
                w.i(178, 0);
                w.f(145, 0.0);
                if let Some(h) = cell.and_then(|x| x.text_height).filter(|h| h.is_finite() && *h > 0.0) {
                    w.f(140, h);
                }
                if cx.modern_table_values {
                    w.s(301, "CELL_VALUE");
                    w.i(93, 4);
                    w.i(90, 4);
                }
                let chars: Vec<char> = cell.map(|x| x.text.chars().collect()).unwrap_or_default();
                let chunks: Vec<String> = chars.chunks(250).map(|c| c.iter().collect()).collect();
                let n = chunks.len();
                for (i, ch) in chunks.iter().enumerate() {
                    w.s(if i + 1 == n { 1 } else { 2 }, ch);
                }
                if n == 0 {
                    w.s(1, "");
                }
                if cx.modern_table_values {
                    w.i(94, 0);
                    w.s(300, "");
                    for (i, ch) in chunks.iter().enumerate() {
                        w.s(if i + 1 == n { 302 } else { 303 }, ch);
                    }
                    if n == 0 {
                        w.s(302, "");
                    }
                    w.s(304, "ACVALUE_END");
                }
            }
        }
        w.s(1001, dxf_ext::APP);
        w.s(1000, "TABLE");
        w.i(1070, i64::from(t.title));
        w.i(1070, i64::from(t.header));
        w.f(1040, t.text_height);
        w.s(1000, &t.style);
        for c in crate::dxf_table::table_xdata(t) {
            w.s(1000, c);
        }
    }
}

fn write_annotations_entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    match &e.kind {
        EntityKind::MLeader(m) if !cx.native_mleader() => mleader_fallback(w, d, e, m, owner, paper, cx),
        EntityKind::MLeader(m) => {
            let scaled = cx.at_default(e);
            let m = match scaled.as_ref().map(|s| &s.kind) {
                Some(EntityKind::MLeader(s)) => s,
                _ => m,
            };
            w.s(0, "MULTILEADER");
            common(w, e, owner, paper, "AcDbMLeader");
            let mut tags = cx.mleader_kept(d, e, m).unwrap_or_else(|| cx.mleader_tags(d, m));
            if let Some(o) = cx.anno.objs.get(&e.handle) {
                crate::dxf_anno::mleader_at(&mut tags, crate::dxf_anno::default_factor(o));
                crate::dxf_anno::mleader_annotative(&mut tags);
            }
            w.t.extend(tags);
            cx.anno_xdata(w, e);
        }
        EntityKind::Leader(l) => {
            w.s(0, "LEADER");
            common(w, e, owner, paper, "AcDbLeader");
            w.s(3, &l.style);
            w.i(71, i64::from(l.arrow));
            w.i(72, i64::from(l.spline));
            w.i(76, l.vertices.len() as i64);
            for v in &l.vertices {
                w.p(10, *v);
            }
            // Its overrides, as a dimension's. Other `ACAD` data kept for the leader joins this
            // run when the file is finished (`dxf_raw`).
            dstyle_xdata(w, &l.overrides, cx);
            let colors = dxf_ext::true_colors_xdata(&l.overrides);
            if !colors.is_empty() {
                w.s(1001, dxf_ext::APP);
                w.xdata(colors);
            }
        }
        EntityKind::Image(i) => {
            // Every image has its IMAGEDEF (planned in `write`); the fallback never happens.
            let Some((def, reactor)) = cx.images.by_entity.get(&e.handle) else { return };
            w.s(0, "IMAGE");
            common(w, e, owner, paper, "AcDbRasterImage");
            w.t.extend(crate::dxf_image::entity_tags(i, def, reactor));
        }
        EntityKind::Solid(s) | EntityKind::Trace(s) => {
            let solid = matches!(e.kind, EntityKind::Solid(_));
            w.s(0, if solid { "SOLID" } else { "TRACE" });
            common(w, e, owner, paper, "AcDbTrace");
            // The corners of a SOLID are at one elevation of its plane: pieces that kept the normal
            // of the plane they were cut from (an arrowhead of an exploded dimension) are written in
            // world form, as before.
            let flat = |n: Vec3| s.corners.iter().all(|&p| (to_ocs(n, p).z - to_ocs(n, s.corners[0]).z).abs() <= 1e-9 * (1.0 + p.len()));
            let n = plane_normal(e).filter(|&n| flat(n));
            let c = s.corners.map(|p| n.map_or(p, |n| to_ocs(n, p)));
            w.p(10, c[0]);
            w.p(11, c[1]);
            w.p(12, c[2]);
            w.p(13, c[3]);
            plane_thickness(w, e, n);
            write_plane_normal(w, e, n);
        }
        EntityKind::Face3d(f) => {
            w.s(0, "3DFACE");
            common(w, e, owner, paper, "AcDbFace");
            w.p(10, f.corners[0]);
            w.p(11, f.corners[1]);
            w.p(12, f.corners[2]);
            w.p(13, f.corners[3]);
            w.i(70, i64::from(f.hidden_edges));
        }
        _ => {}
    }
}

/// A loop's edge groups as kept. With `fit_counts`, a spline edge (72 = 4) read from a file older
/// than 2010, which has no fit count (97), gets `97 0` after its control points.
fn write_kept_edges(w: &mut W, groups: &[cadcraft_doc::RawTag], fit_counts: bool) {
    let mut uncounted = false;
    for tag in groups.iter().map(crate::dxf_raw::tag) {
        // The count comes before the tangents (12/22, 13/23, either alone) and the next edge.
        if uncounted && matches!(tag.code, 72 | 12 | 13) {
            w.i(97, 0);
            uncounted = false;
        }
        match tag.code {
            72 => uncounted = fit_counts && tag.i64() == 4,
            97 => uncounted = false,
            _ => {}
        }
        w.t.push(tag);
    }
    if uncounted {
        w.i(97, 0);
    }
}

/// Writes a HATCH: its pattern name, solid and associative flags, its boundary loops, and for a
/// pattern fill its angle, scale, double flag and pattern lines.
fn write_hatch_entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    if let EntityKind::Hatch(h) = &e.kind {
        w.s(0, "HATCH");
        common(w, e, owner, paper, "AcDbHatch");
        // Its elevation runs along its normal, written as Z: one facing down is at the negative.
        // Exact for a normal of 0,0,-1; the reader brings a tilted hatch into plan with normal Z.
        let elevation = if e.common.extrusion.z < 0.0 { -h.elevation } else { h.elevation };
        w.p(10, Vec3::new(0.0, 0.0, elevation));
        w.p(210, Vec3::Z);
        w.s(2, &h.pattern);
        w.i(70, i64::from(h.solid));
        w.i(71, i64::from(h.associative));
        w.i(91, h.loops.len() as i64);
        // Derived (4) is written only with the pixel size the file gave this hatch. AutoCAD
        // refuses the bit with no group 47, and a stand-in size draws a pattern fill solid
        // (#3664). A size that was read is written back with the bit (#3972).
        let pixel_size = h.pixel_size.filter(|size| size.is_finite() && *size > 0.0);
        let keep_derived = pixel_size.is_some() && h.loops.iter().any(|l| l.boundary_flags.unwrap_or(0) & 4 != 0);
        // The edges of the loops that had elliptic or spline ones, as the file gave them, while
        // the boundary is as read (#4182): the loop is not turned into a polyline.
        let edges = d.foreign.kept.get(&e.handle).filter(|k| {
            k.fingerprint == crate::dxf_kept::hatch_fingerprint(h) && crate::dxf_kept::fits_target(d.foreign.kept_version.as_deref(), cx.target)
        });
        // The retained loops are in loop order: one pass over them, not a search for each loop.
        let mut retained = edges.into_iter().flat_map(|k| k.parts.iter()).peekable();
        for (index, l) in h.loops.iter().enumerate() {
            // Polyline (2), External (1) from `outer`, and Textbox (8) and Outermost (16) as read.
            let derived = if keep_derived { l.boundary_flags.unwrap_or(0) & 4 } else { 0 };
            let flags = 2 | i64::from(l.outer) | (l.boundary_flags.unwrap_or(0) & (8 | 16)) | derived;
            if let Some((_, groups)) = retained.next_if(|(i, _)| *i == index) {
                w.i(92, flags & !2);
                // From 2010 a spline edge counts its fit points, 0 when it has none, and the DWG
                // bridge's reader takes the next 97 for that count in every version.
                write_kept_edges(w, groups, cx.edge_fit_counts);
            } else {
                w.i(92, flags);
                let has_bulge = l.vertices.iter().any(|v| v.bulge != 0.0);
                w.i(72, i64::from(has_bulge));
                w.i(73, 1);
                w.i(93, l.vertices.len() as i64);
                for v in &l.vertices {
                    w.p2(10, v.p);
                    if has_bulge {
                        w.f(42, v.bulge);
                    }
                }
            }
            // Source boundary objects of an associative hatch (the ones still beside it, in
            // its space or block, which carry the hatch as a reactor).
            let own = e.handle.hex();
            let sources: Vec<String> =
                l.sources.iter().filter(|s| h.associative && w.reactors.get(*s).is_some_and(|r| r.contains(&own))).map(|s| s.hex()).collect();
            w.i(97, sources.len() as i64);
            for s in &sources {
                w.s(330, s);
            }
        }
        w.i(75, i64::from(h.style));
        // Pattern type: 0 for a user-defined hatch (its lines come from its angle, spacing and
        // double flag, groups 52, 41 and 77); 1 for a predefined (library) pattern.
        let user = cadcraft_doc::library::is_user_pattern(&h.pattern);
        w.i(76, if user { 0 } else { 1 });
        // Angle, scale and double flag are a pattern fill's: AutoCAD 2024 writes none of them on a
        // solid or gradient fill, and refuses a file whose solid HATCH has any of them ("Error:
        // expected group code 98", the whole drawing discarded; measured).
        if !h.solid {
            w.f(52, h.angle.to_degrees());
            w.f(41, h.scale);
            // The lines read from the file, else the library's pattern of that name.
            let lines = if h.pattern_lines.is_empty() {
                cadcraft_doc::library::pattern_for(d, &h.pattern).map(|p| p.lines).unwrap_or_default()
            } else {
                h.pattern_lines.clone()
            };
            // Double hatch area (group 77): a user-defined hatch's second family, at right angles.
            w.i(77, i64::from(user && lines.len() > 1));
            // The number of pattern definition lines, then each line's angle, base point, offset
            // and dashes, scaled and rotated as the hatch draws them. The DXF Reference has no
            // user-defined exception: its families are listed here as any pattern's are, and a
            // reader given 78 = 0 has no lines to draw.
            w.i(78, lines.len() as i64);
            // The scale the renderer and the reader use: one too small to draw is 1, so a resave
            // writes the lines it read back.
            let k = cadcraft_doc::library::effective_hatch_pattern_scale(h.scale);
            for pl in lines {
                // Lines read from a file and not touched since write back the file's own numbers
                // (#4586): deriving them again from the unit-scale form drifts in the last digit.
                // Compared bit for bit: a signed-zero edit is an edit, and a derived NaN that is
                // unchanged still matches itself.
                if let Some(f) = pl.file.as_ref().filter(|f| {
                    same(f.derived.0, pl.angle)
                        && same2(f.derived.1, pl.origin)
                        && same2(f.derived.2, pl.delta)
                        && f.derived.3.len() == pl.dashes.len()
                        && f.derived.3.iter().zip(&pl.dashes).all(|(a, b)| same(*a, *b))
                        && same(f.hatch_angle, h.angle)
                        && same(f.hatch_scale, k)
                        && same2(f.hatch_origin, (h.origin.x, h.origin.y))
                }) {
                    w.f(53, f.angle_deg);
                    w.f(43, f.base.0);
                    w.f(44, f.base.1);
                    w.f(45, f.offset.0);
                    w.f(46, f.offset.1);
                    w.i(79, f.dashes.len() as i64);
                    for dsh in &f.dashes {
                        w.f(49, *dsh);
                    }
                    continue;
                }
                let ang = pl.angle.to_radians() + h.angle;
                w.f(53, ang.to_degrees());
                let o = h.origin + Vec2::new(pl.origin.0, pl.origin.1).rotate(h.angle) * k;
                w.f(43, o.x);
                w.f(44, o.y);
                let dl = Vec2::new(pl.delta.0, pl.delta.1).rotate(ang) * k;
                w.f(45, dl.x);
                w.f(46, dl.y);
                w.i(79, pl.dashes.len() as i64);
                for dsh in pl.dashes {
                    w.f(49, dsh * k);
                }
            }
        }
        // Group 47 immediately before the seed-point count. Only when a derived path is written:
        // a size with no derived path is not part of this hatch's boundary.
        if let Some(size) = pixel_size.filter(|_| keep_derived) {
            w.f(47, size);
        }
        w.i(98, 0);
        if let Some(g) = &h.gradient {
            // A DXF before 2004 has no gradient groups, and AutoCAD 2027 refuses one with them
            // (#4756). The DWG bridge's text is R2000 but takes them for any DWG version.
            if cx.bridge || cx.target >= Version::R2004 {
                gradient_groups(w, g);
            }
            gradient_xdata(w, g, cx.bridge);
        }
        hatch_xdata(w, h);
    }
}

fn write_viewport_entity(w: &mut W, d: &Drawing, e: &Entity, owner: &str, paper: bool, cx: &Ctx) {
    if let EntityKind::Viewport(v) = &e.kind {
        paper_view(w, d, e, owner, cx);
        w.s(0, "VIEWPORT");
        common(w, e, owner, paper, "AcDbViewport");
        w.p(10, v.center);
        w.f(40, v.width);
        w.f(41, v.height);
        // Status 68: a positive value is "on" (the stacking order; 1 is the active viewport), 0 off.
        w.i(68, if v.on { i64::from(v.id.clamp(1, 32767)) } else { 0 });
        w.i(69, i64::from(v.id));
        // Within one turn, so a hostile twist (from JSON or MCP) writes a sane angle.
        let twist = cadcraft_geom::norm_angle(v.view_twist());
        // The view centre in display coordinates (turned by the twist).
        if v.from_below {
            w.p2(12, dxf_ext::model_center_to_below(v.view_center, twist));
            w.p(16, Vec3::new(0.0, 0.0, -1.0));
        } else {
            w.p2(12, dxf_ext::model_center_to_dcs(v.view_center, twist));
        }
        w.f(45, v.view_height);
        // View twist (degrees), when the viewport has one.
        if twist != 0.0 {
            w.f(51, twist.to_degrees());
        }
        // Status flags: 16384 = display locked, 32768 = always set, 65536 = clipped by the
        // 340 entity, 131072 = off.
        let clip = v.clip.filter(|h| *h != e.handle && d.entity(*h).is_some());
        let flags = 32768 | if v.locked { 16384 } else { 0 } | if clip.is_some() { 65536 } else { 0 } | if v.on { 0 } else { 131072 };
        // AutoCAD's frozen-layer list, before group 90 as in the DXF Reference: one pointer per
        // layer, to its LAYER record. A name with no record goes in CADCraft's xdata below.
        let mut unrecorded: Vec<String> = Vec::new();
        for name in &v.frozen_layers {
            match w.layers.get(&name.to_ascii_uppercase()).cloned() {
                Some(h) => w.s(if cx.frozen_341 { 341 } else { 331 }, h),
                None => unrecorded.push(name.clone()),
            }
        }
        w.i(90, flags);
        if let Some(h) = clip {
            w.s(340, h.hex());
        }
        // The viewport's own UCS. Its other unmodelled groups (`extra`) go in after this, just
        // before the xdata (dxf_raw::finish).
        if v.ucs.is_some() || v.ucs_per_viewport {
            w.i(71, i64::from(v.ucs_per_viewport));
        }
        // The named and base UCS that are still in the UCS table.
        let mut ucs_names = (None, None);
        if let Some(u) = &v.ucs {
            w.p(110, u.origin);
            w.p(111, u.x_axis);
            w.p(112, u.y_axis);
            w.i(79, i64::from(u.ortho));
            w.f(146, u.elevation);
            ucs_names = (live_ucs(&w.ucss, &u.named), live_ucs(&w.ucss, &u.base));
            for (code, name) in [(345, &ucs_names.0), (346, &ucs_names.1)] {
                if let Some((_, h)) = name {
                    w.s(code, h.clone());
                }
            }
        }
        let has_ucs_names = ucs_names.0.is_some() || ucs_names.1.is_some();
        let has_extra = v.extra.iter().any(|t| !crate::dxf_raw::is_pointer(t.code));
        // One CADCraft xdata group holds all the lists: readers stop at the first group of an app.
        if !unrecorded.is_empty() || !v.layer_colors.is_empty() || has_ucs_names || has_extra {
            w.s(1001, dxf_ext::APP);
            if !unrecorded.is_empty() {
                w.xdata(dxf_ext::frozen_xdata(&unrecorded));
            }
            if !v.layer_colors.is_empty() {
                w.xdata(dxf_ext::layer_colors_xdata(&v.layer_colors));
            }
            if has_ucs_names {
                w.xdata(dxf_ext::ucs_xdata(ucs_names.0.map(|(n, _)| n), ucs_names.1.map(|(n, _)| n)));
            }
            if has_extra {
                w.xdata(dxf_ext::extra_xdata(&v.extra));
            }
        }
    }
}

fn write_wipeout_entity(w: &mut W, _d: &Drawing, e: &Entity, owner: &str, paper: bool, _cx: &Ctx) {
    if let EntityKind::Wipeout(wo) = &e.kind {
        // A 1x1 image spanning the boundary's extents. Clip vertices are in pixel space, whose origin is
        // the image's top-left corner with y pointing down: the reader maps each vertex back through
        // insert + u * (x + 0.5) + v * (0.5 - y).
        // Polygonal clip boundaries are closed, so the first vertex is repeated when needed.
        let b = Bounds2::from_points(wo.boundary.iter().copied());
        let o = if b.is_empty() { Vec2::ZERO } else { b.min };
        let (sx, sy) = (if b.width() > 0.0 { b.width() } else { 1.0 }, if b.height() > 0.0 { b.height() } else { 1.0 });
        w.s(0, "WIPEOUT");
        common(w, e, owner, paper, "AcDbWipeout");
        w.i(90, 0);
        w.p(10, Vec3::new(o.x, o.y, 0.0));
        w.p(11, Vec3::new(sx, 0.0, 0.0));
        w.p(12, Vec3::new(0.0, sy, 0.0));
        w.p2(13, Vec2::new(1.0, 1.0));
        // Display flags 7 = show image, show unaligned, use clipping boundary; clipping on; default brightness/contrast/fade.
        w.i(70, 7);
        w.i(280, 1);
        w.i(281, 50);
        w.i(282, 50);
        w.i(283, 0);
        w.i(71, 2);
        let pts = wo.closed_boundary();
        w.i(91, pts.len() as i64);
        for q in pts.iter() {
            w.p2(14, Vec2::new((q.x - o.x) / sx - 0.5, 0.5 - (q.y - o.y) / sy));
        }
    }
}

fn write_other_entity(w: &mut W, _d: &Drawing, e: &Entity, owner: &str, paper: bool, _cx: &Ctx) {
    match &e.kind {
        EntityKind::Tolerance(t) => {
            w.s(0, "TOLERANCE");
            common(w, e, owner, paper, "AcDbFcf");
            w.s(3, &t.style);
            w.p(10, t.insert);
            w.s(1, &t.text);
            w.p(11, t.dir);
        }
        // Entity types CADCraft doesn't model aren't written; the save command reports them.
        EntityKind::Unknown(_) => {}
        _ => {}
    }
}

/// A multileader for a file older than 2007 (no MULTILEADER): a LEADER per leader line, running
/// along the landing, plus its MTEXT or its block's INSERT, with the multileader's properties. The
/// leaders carry the multileader's own arrowhead, not the current dimension style's.
fn mleader_fallback(w: &mut W, d: &Drawing, e: &Entity, m: &MLeader, owner: &str, paper: bool, cx: &Ctx) {
    let part = |w: &mut W, kind: EntityKind| Entity { handle: Handle::parse_hex(&w.h()).unwrap_or(Handle(0)), common: e.common.clone(), kind };
    let style = d.header.str("DIMSTYLE", "Standard");
    let overrides: serde_json::Map<String, serde_json::Value> =
        [("arrowSize", m.arrow_size.into()), ("scale", 1.0.into()), ("leaderArrowBlock", "".into())]
            .map(|(k, v)| (k.to_string(), v))
            .into_iter()
            .collect();
    let leader = |vertices: Vec<Vec3>, arrow: bool, spline: bool| {
        EntityKind::Leader(Leader { vertices, arrow, spline, style: style.clone(), overrides: overrides.clone() })
    };
    // The landing runs from the leader lines' common end toward the content.
    let content = m.text.as_ref().map(|t| t.insert).or(m.block.as_ref().map(|b| b.insert));
    let landing_end = content.filter(|_| m.dogleg > 0.0).map(|c| {
        let dogleg = if c.x >= m.landing.x { m.dogleg } else { -m.dogleg };
        m.landing + Vec3::new(dogleg, 0.0, 0.0)
    });
    for (i, arm) in m.leaders.iter().take(64).enumerate() {
        let mut vertices = arm.clone();
        vertices.push(m.landing);
        // One leader carries the landing they share. A spline would bend through it.
        if let Some(end) = landing_end.filter(|_| i == 0 && !m.spline) {
            vertices.push(end);
        }
        let le = part(w, leader(vertices, true, m.spline));
        entity(w, d, &le, owner, paper, cx);
    }
    if let Some(end) = landing_end.filter(|_| m.spline && !m.leaders.is_empty()) {
        let le = part(w, leader(vec![m.landing, end], false, false));
        entity(w, d, &le, owner, paper, cx);
    }
    if let Some(t) = &m.text {
        let te = part(w, EntityKind::MText(t.clone()));
        entity(w, d, &te, owner, paper, cx);
    }
    if let Some(ins) = &m.block {
        let ie = part(w, EntityKind::Insert(ins.clone()));
        entity(w, d, &ie, owner, paper, cx);
    }
}

/// A hatch's gradient fill (DXF Reference, HATCH group codes 450–470): two-colour gradient
/// with its rotation (radians), shift (0 = centered, 1 = shifted) and per-colour 463 records
/// carrying ACI (63) and, for true colours, the RGB value (421).
fn gradient_groups(w: &mut W, g: &Gradient) {
    w.i(450, 1);
    w.i(451, 0);
    w.f(460, g.angle);
    w.f(461, if g.centered { 0.0 } else { 1.0 });
    w.i(452, 0);
    w.f(462, 0.0);
    w.i(453, 2);
    for (k, c) in [(0.0, g.color1), (1.0, g.color2)] {
        w.f(463, k);
        match c {
            Color::True(rgb) => {
                w.i(63, i64::from(cadcraft_color::nearest_aci(rgb)));
                w.i(421, i64::from(rgb.to_u32()));
            }
            c => w.i(63, i64::from(c.to_aci())),
        }
    }
    w.s(470, &g.name);
}

/// The same gradient as `CADCRAFT` xdata, for the files without [`gradient_groups`]: DXF and DWG
/// before 2004.
fn gradient_xdata(w: &mut W, g: &Gradient, bridge: bool) {
    w.s(1001, dxf_ext::APP);
    w.s(1000, "GRADIENT");
    w.s(1000, dxf_ext::xdata_str(&g.name, bridge));
    w.f(1040, g.angle);
    w.i(1070, i64::from(g.centered));
    w.s(1000, g.color1.name());
    w.s(1000, g.color2.name());
}

/// The groups of the arc `a` from its circle on. A tilted plane is written as it is; the plain one, and a
/// flat one facing down (#4695), as `write_arc`.
fn write_arc_body(w: &mut W, e: &Entity, a: &cadcraft_doc::Arc) {
    match plane_normal(e) {
        Some(n) => write_tilted_arc(w, e, a, n),
        None => write_arc(w, e, a),
    }
}

/// The groups of the arc `a` in the tilted plane of normal `n`, from its circle on: its centre in that
/// plane's own coordinates, its normal, and its angles as the reader turned them for a plane facing down.
fn write_tilted_arc(w: &mut W, e: &Entity, a: &cadcraft_doc::Arc, n: Vec3) {
    plane_thickness(w, e, Some(n));
    w.p(10, to_ocs(n, a.center));
    w.f(40, a.radius);
    write_plane_normal(w, e, Some(n));
    let (start, end) = arc_angles(Some(n), a.start, a.end);
    w.s(100, "AcDbArc");
    w.f(50, start.to_degrees());
    w.f(51, end.to_degrees());
}

/// The groups of the arc `a` from its circle on, for a plane within 1e-3 of the Z axis (a tilted one is
/// written by `write_tilted_arc`). One facing down is written with normal 0,0,-1, the centre and the
/// angles seen from below, as it was read (#4695): seen from above its angles run the other way, so
/// without the normal its start and end would change places.
fn write_arc(w: &mut W, e: &Entity, a: &cadcraft_doc::Arc) {
    if e.common.extrusion.z < 0.0 {
        if e.common.thickness != 0.0 {
            w.f(39, e.common.thickness);
        }
        w.p(10, Vec3::new(-a.center.x, a.center.y, -a.center.z));
        w.f(40, a.radius);
        w.p(210, Vec3::new(0.0, 0.0, -1.0));
        w.s(100, "AcDbArc");
        let below = |angle: f64| cadcraft_geom::norm_angle(std::f64::consts::PI - angle).to_degrees();
        w.f(50, below(a.end));
        w.f(51, below(a.start));
    } else {
        thickness(w, e);
        w.p(10, a.center);
        w.f(40, a.radius);
        w.s(100, "AcDbArc");
        w.f(50, a.start.to_degrees());
        w.f(51, a.end.to_degrees());
    }
}

/// Group 39 (thickness) of the entities written with no normal ([`plane_thickness`] covers those that
/// are written with one), only when set. They extrude along Z: one whose normal points down Z extrudes
/// the other way, and its thickness changes sign. That is exact for a normal of 0,0,-1; a tilted
/// one pointing partly down only gets the closer of the two directions.
fn thickness(w: &mut W, e: &Entity) {
    let t = if e.common.extrusion.z < 0.0 { -e.common.thickness } else { e.common.thickness };
    if t != 0.0 {
        w.f(39, t);
    }
}

/// The normal of the tilted plane a 2D object lies in (an elevation drawn in a vertical plane,
/// say): its extrusion when that leaves the Z axis, either way up, by more than the 1e-3 of its
/// Z component the readers allow as noise. `None` for the ordinary plane and for (0,0,-1), which MIRROR
/// leaves: the reader turned that one into world coordinates and it is written as such, without a
/// normal (an arc facing down alone keeps its normal, `write_arc`). A normal no longer than
/// `cadcraft_geom::EPS` names no plane: `Mat4::ocs` takes it as the Z axis, so `to_ocs` would leave the
/// points as they are beside a written normal. The same goes for one whose length overflows to
/// infinity (`Vec3::normalized` gives zero for it), though its components are finite.
fn plane_normal(e: &Entity) -> Option<Vec3> {
    let n = e.common.extrusion;
    (n.is_finite() && n.len().is_finite() && n.len() > cadcraft_geom::EPS && n.x.hypot(n.y) > 1e-3 * n.z.abs()).then_some(n)
}

/// Whether `axis` lies in the plane of normal `n` (to 1e-6 of their lengths). A zero axis does. Both
/// are scaled by their largest component first, so a huge axis does not overflow its length.
fn perpendicular(n: Vec3, axis: Vec3) -> bool {
    let scaled = |v: Vec3| {
        let max = v.x.abs().max(v.y.abs()).max(v.z.abs());
        if max > 0.0 && max.is_finite() { Vec3::new(v.x / max, v.y / max, v.z / max) } else { v }
    };
    let (n, axis) = (scaled(n), scaled(axis));
    n.dot(axis).abs() <= 1e-6 * n.len() * axis.len()
}

/// The angles of an arc as written, in the plane `n` that is written. The reader turns the angles of
/// any extrusion with negative z round; they are turned back for a tilted plane.
fn arc_angles(n: Option<Vec3>, start: f64, end: f64) -> (f64, f64) {
    match n {
        Some(n) if n.z < 0.0 => (cadcraft_geom::norm_angle(std::f64::consts::PI - end), cadcraft_geom::norm_angle(std::f64::consts::PI - start)),
        _ => (start, end),
    }
}

/// The parameters of an ellipse as written: those of a partial ellipse in a plane facing down were
/// turned round when read, and are turned back.
fn ellipse_params(n: Option<Vec3>, start: f64, end: f64) -> (f64, f64) {
    let partial = (cadcraft_geom::ccw_sweep(start, end) - std::f64::consts::TAU).abs() > 1e-9;
    match n {
        Some(n) if n.z < 0.0 && partial => (cadcraft_geom::norm_angle(-end), cadcraft_geom::norm_angle(-start)),
        _ => (start, end),
    }
}

/// Group 210 for an entity in a tilted plane `n` ([`plane_normal`]).
fn write_plane_normal(w: &mut W, e: &Entity, n: Option<Vec3>) {
    if n.is_some() {
        extrusion(w, e);
    }
}

/// Group 39 of an entity in a tilted plane: along the normal that is written, so its sign stays.
/// Any other entity: as [`thickness`].
fn plane_thickness(w: &mut W, e: &Entity, n: Option<Vec3>) {
    if n.is_some() {
        if e.common.thickness != 0.0 {
            w.f(39, e.common.thickness);
        }
    } else {
        thickness(w, e);
    }
}

/// World point `p` in the object coordinate system of extrusion `n`: the inverse of the readers'
/// OCS to WCS (the frame is orthonormal, so its transpose). The frame is that of the direction
/// [`extrusion`] writes, not of the stored vector: a reader builds its frame from the written
/// numbers, and the arbitrary axis algorithm switches its reference axis at 1/64, where the last
/// bit of a separately normalized vector could otherwise choose the other axis.
fn to_ocs(n: Vec3, p: Vec3) -> Vec3 {
    let m = cadcraft_geom::Mat4::ocs(unit_extrusion(n).unwrap_or(n)).m;
    Vec3::new(
        m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z,
        m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z,
        m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z,
    )
}

/// The unit direction of extrusion `v` as group 210 holds it, `None` for a vector that is not a
/// direction (zero or not finite).
fn unit_extrusion(v: Vec3) -> Option<Vec3> {
    // Zero and non-finite vectors are not a direction. `Vec3::normalized` would also drop a tiny
    // one (its zero threshold is the drawing tolerance) and turn infinity into NaN.
    let max = v.x.abs().max(v.y.abs()).max(v.z.abs());
    if !v.is_finite() || max == 0.0 {
        return None;
    }
    // Scaled by the largest component first: the length of a huge one would overflow to infinity.
    let v = Vec3::new(v.x / max, v.y / max, v.z / max);
    let len = v.len();
    Some(Vec3::new(v.x / len, v.y / len, v.z / len))
}

/// The extrusion (210) of an entity whose points are world coordinates, when it is not the Z axis.
fn extrusion(w: &mut W, e: &Entity) {
    if let Some(n) = unit_extrusion(e.common.extrusion).filter(|&n| n != Vec3::Z) {
        w.p(210, n);
    }
}

/// Hatch origin and background colour as `CADCRAFT` xdata: `1000 HATCH`, the origin as a
/// world position (`1011`, moved with the hatch by other programs) and the background colour
/// name (`1000`, empty for none). The DXF Reference has no HATCH groups for either: other
/// readers get the origin through the pattern lines' base points (43/44), the background isn't
/// carried. Appended to the gradient's `CADCRAFT` xdata when there is one.
fn hatch_xdata(w: &mut W, h: &Hatch) {
    if h.origin == Vec2::ZERO && h.background.is_none() {
        return;
    }
    if h.gradient.is_none() {
        w.s(1001, dxf_ext::APP);
    }
    w.s(1000, "HATCH");
    w.p(1011, h.origin.to3(0.0));
    w.s(1000, h.background.map(Color::name).unwrap_or_default());
}

/// A viewport's named or base UCS with its record handle, if the UCS table still has it.
fn live_ucs<'a>(ucss: &HashMap<String, String>, name: &'a Option<String>) -> Option<(&'a str, String)> {
    let n = name.as_deref()?;
    Some((n, ucss.get(&n.to_ascii_uppercase())?.clone()))
}
