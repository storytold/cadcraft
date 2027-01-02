//! Modify commands: ERASE, MOVE, COPY, ROTATE, SCALE, MIRROR, OFFSET, TRIM, EXTEND, FILLET,
//! CHAMFER, EXPLODE, STRETCH, BREAK, JOIN (arrays: `array`; draw order: `draworder`).

use cadcraft_doc::{Entity, EntityKind, Handle, Prim};
use cadcraft_geom::{
    Arc, Circle, Line, Mat3, PolyVertex, Polyline, Segment, TAU, Vec2, angle_in_sweep, ccw_sweep, intersect_ext, line_line_infinite, norm_angle,
};
use serde_json::{Value, json};

use super::helpers::{arc, arc_at, circle, line, lwpoly, v3};

use super::machines::{SelOutcome, SelectPhase, number};
use super::trimextend::{self, TrimM};
use super::{CommandSpec, bad, bool_or, f64_or, f64_req, point_param, point_req, points_param, str_param, targets};

use crate::select::{SelectKind, SelectMode};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

mod break_join;
mod explode;
mod extrim;
mod fillet;
mod mirror_attribs;
pub(super) use mirror_attribs::has_mirror_shift;
mod mirror_text;
mod offset;
mod oops;
mod scale_xy;
mod select_then;
mod stretch;
mod transform;
mod trim;

pub(crate) use break_join::check_join_space;
use break_join::{BreakAtPointM, BreakM, run_break, run_breakat, run_join};
use explode::run_explode;
pub(crate) use explode::{
    ProxyAs, arc_splits_when_stretched, explode_kind, explode_proxies, explode_with, keep_skewed, place_at, place_in_z, push_pieces, stretched_pieces,
};
use fillet::{FilletM, run_chamfer, run_fillet};
use offset::{OffsetM, run_offset};
use oops::run_oops;
pub(crate) use oops::{Erased, erase_kept};
pub use select_then::applied_scale_factor;
use select_then::{DisplaceM, Op, SelectThen};
pub(crate) use select_then::{extents_size, scale_drag_factor, scale_point_unit, scale_preview_factor, selection_extents};
use stretch::{StretchM, run_stretch};
pub(crate) use transform::{
    align_entities, at_elevation, clip_pairs, coupled_count, holds_ole_frame, keep_read_records, mirror_size, ole_refusal, previewed_kind,
    read_records, refuse_coupled_moved, refuse_ole_frames, say_skipped, scale_entities, skipped, skipped_json, transform_entities,
    transform_entities_paired, transform_entities_quiet, transform_reading_forward,
};
use transform::{mirror_entities, mirror_kind, run_copy, run_erase, run_mirror, run_move, run_rotate, run_scale};
#[cfg(test)]
pub(crate) use trim::GATHERED;
pub(crate) use trim::{
    EdgeSet, Edges, NO_CUT, edge_segments, extend_against, extend_kind, extended, inherit, json_pick_error, trim, trim_against, trim_kind, trimmed,
};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        extrim::spec(),
        CommandSpec::new("erase", "Erase", run_erase)
            .menu(&["Modify", "Erase"])
            .alias(&["e", "delete"])
            .params("{handles?: [hex]} (default: selection)")
            .interactive(|_| Ok(Box::new(SelectThen::new(Op::Erase)))),
        CommandSpec::new("oops", "Oops", run_oops).params("{} (brings back what the last ERASE, BLOCK or -WBLOCK removed)"),
        CommandSpec::new("move", "Move", run_move)
            .menu(&["Modify", "Move"])
            .alias(&["m"])
            .params("{handles?, from?: [x,y], to?: [x,y] | delta: [dx,dy]}")
            .interactive(|_| Ok(Box::new(DisplaceM::new(Op::Move)))),
        CommandSpec::new("copy", "Copy", run_copy)
            .menu(&["Modify", "Copy"])
            .alias(&["co", "cp"])
            .params("{handles?, delta: [dx,dy] | from,to, count?: n}")
            .interactive(|_| Ok(Box::new(DisplaceM::new(Op::Copy)))),
        CommandSpec::new("rotate", "Rotate", run_rotate)
            .menu(&["Modify", "Rotate"])
            .alias(&["ro"])
            .params("{handles?, base: [x,y], angle (degrees), copy?: bool}")
            .interactive(|_| Ok(Box::new(SelectThen::new(Op::Rotate)))),
        CommandSpec::new("scale", "Scale", run_scale)
            .menu(&["Modify", "Scale"])
            .alias(&["sc"])
            .params("{handles?, base: [x,y] or [x,y,z] (default Z: ELEVATION), factor or (x, y) in planar UCS axes, copy?: bool}")
            .interactive(|_| Ok(Box::new(SelectThen::new(Op::Scale)))),
        CommandSpec::new("mirror", "Mirror", run_mirror)
            .menu(&["Modify", "Mirror"])
            .alias(&["mi"])
            .params("{handles?, p1, p2, erase?: bool}")
            .interactive(|_| Ok(Box::new(SelectThen::new(Op::Mirror)))),
        CommandSpec::new("stretch", "Stretch", run_stretch)
            .menu(&["Modify", "Stretch"])
            .alias(&["s"])
            .params("{window: [[x,y],[x,y]] | polygon: [[x,y],...] | fence: [[x,y],...], delta: [dx,dy]}")
            .interactive(|_| Ok(Box::new(StretchM::default()))),
        CommandSpec::new("offset", "Offset", run_offset)
            .menu(&["Modify", "Offset"])
            .alias(&["o"])
            .params("{handle, distance, side: [x,y], erase?: bool, layer?: \"source\"|\"current\"}")
            .interactive(|s| Ok(Box::new(OffsetM::new(s)))),
        CommandSpec::new("trim", "Trim", trimextend::run_trim)
            .menu(&["Modify", "Trim"])
            .alias(&["tr"])
            .params(concat!(
                "{handle, pick: [x,y]} | {fence: [[x,y],...]} | {crossing: [[x,y],[x,y]]}; edges?: [hex] (default: every object; a polyline that is one of them, or every object in Standard mode, also cuts itself at its vertices and crossings), edgeMode?: \"extend\"|\"none\", mode?: \"quick\"|\"standard\" ",
                "→ {handles: the object (kept, reshaped) then the new pieces; none when it was erased} (pick) | {trimmed} (fence, crossing). ",
                "For handle+pick: handle is the object to trim; pick selects the portion of that object to remove ",
                "(normally a point on it, away from a cutting intersection); edges are the cutting edges. The JSON default is standard mode."
            ))
            .interactive(|_| Ok(Box::new(TrimM::new(false)))),
        CommandSpec::new("extend", "Extend", trimextend::run_extend)
            .menu(&["Modify", "Extend"])
            .alias(&["ex"])
            .params(concat!(
                "{handle, pick: [x,y]} | {fence: [[x,y],...]} | {crossing: [[x,y],[x,y]]}; ",
                "edges?: [hex], edgeMode?: \"extend\"|\"none\". ",
                "For handle+pick: handle is the object to extend; pick points toward the boundary to extend to ",
                "(normally a point on that boundary), selecting the nearer end of the object ",
                "(of an open polyline, the end on the pick's side of its middle parameter); ",
                "edges are the boundary edges, and the nearest forward intersection is used."
            ))
            .interactive(|_| Ok(Box::new(TrimM::new(true)))),
        CommandSpec::new("fillet", "Fillet", run_fillet)
            .menu(&["Modify", "Fillet"])
            .alias(&["f"])
            .params("{h1, p1, h2, p2, radius?, trim?: bool} (lines, arcs, circles) | {handle, polyline: true, radius?}")
            .interactive(|s| Ok(Box::new(FilletM::new(s, false)))),
        CommandSpec::new("chamfer", "Chamfer", run_chamfer)
            .menu(&["Modify", "Chamfer"])
            .alias(&["cha"])
            .params("{h1, p1, h2, p2, d1?, d2? | length, angle (degrees), trim?: bool} | {handle, polyline: true, d1?, d2? | length, angle}")
            .interactive(|s| Ok(Box::new(FilletM::new(s, true)))),
        CommandSpec::new("explode", "Explode", run_explode)
            .menu(&["Modify", "Explode"])
            .alias(&["x", "xp", "xplode"])
            .params("{handles?} | {proxies: true} → {exploded: every proxy of the drawing, as ordinary objects}")
            .interactive(|_| Ok(Box::new(SelectThen::new(Op::Explode)))),
        CommandSpec::new("break", "Break", run_break)
            .menu(&["Modify", "Break"])
            .alias(&["br"])
            .params("{handle, p1, p2} → {handles: the object (kept, reshaped) then the new pieces; none when nothing is left, withoutFitPoints?: the pieces of a spline split at one point that could not keep fit points without changing the curve}")
            .interactive(|_| Ok(Box::new(BreakM::default()))),
        CommandSpec::new("breakatpoint", "Break At Point", run_breakat)
            .menu(&["Modify", "Break At Point"])
            .params("{handle, at} → {handles: the object (kept, reshaped) then the new piece, withoutFitPoints?: the pieces of a spline split at one point that could not keep fit points without changing the curve}")
            .interactive(|_| Ok(Box::new(BreakAtPointM::default()))),
        CommandSpec::new("join", "Join", run_join)
            .menu(&["Modify", "Join"])
            .alias(&["j"])
            .params("{handles?, close?: bool (a single arc becomes its circle, an elliptical arc its full ellipse)}")
            .interactive(|_| Ok(Box::new(SelectThen::new(Op::Join)))),
    ]
}

pub(crate) fn _unused(_: Circle) {}
