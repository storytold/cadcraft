//! The contents of a dimension's anonymous `*D` block: the dimension's graphics as plain objects.

use cadcraft_doc::{Common, Dimension, Line, Lineweight, LwPolyline, MText, Solid};
use cadcraft_geom::PolyVertex;

use super::{Color, DimGeometry, Drawing, Entity, EntityKind, Handle, LineRole, Vec2, dim_draw::styled_dimension};

/// Anonymous dimension blocks (`*D1`…) with the rendered geometry, as consumers expect.
///
/// The entities of the block of dimension `dm` on layer `layer`, with handle 0, measured as in
/// paper space (`paper`) or model space. The DXF/DWG writer makes the blocks of a saved file
/// with it.
pub fn dim_block_entities(d: &Drawing, dm: &Dimension, layer: &str, paper: bool) -> Vec<Entity> {
    // The dimension as drawn: its overrides, DIMSCALE (0 = the drawing's) and text font.
    let style = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
    // DXF and DWG reopen with filled glyphs even when this view has TEXTFILL off.
    let g = styled_dimension(d, dm, style.clone(), paper, true);
    let mut out = Vec::new();
    // Each part in its style colour (DIMCLRD, DIMCLRE, DIMCLRT), ByBlock when the style says so,
    // as AutoCAD writes them: readers that draw the block drew every part ByBlock, i.e. in the
    // dimension's own colour (#1052).
    let in_color = |color: Color| Common { layer: layer.into(), color, ..Common::default() };
    let (dim_c, ext_c, text_c) = (in_color(style.dim_line_color), in_color(style.ext_line_color), in_color(style.text_color));
    let line_entities = |i: usize, l: &[Vec2]| -> Vec<Entity> {
        let mut c = match g.line_roles.get(i) {
            Some(LineRole::Ext) => ext_c.clone(),
            _ => dim_c.clone(),
        };
        // Lineweight and linetype ByBlock stay ByBlock, as the colours do.
        (c.lineweight, c.linetype) = g.line_pen(d, &style, i, (Lineweight::ByBlock, "ByBlock"));
        let entity = |kind: EntityKind| Entity { handle: Handle(0), common: c.clone(), kind };
        match l {
            // A run of several pieces (an arc, an open arrowhead) is one polyline whose linetype
            // runs along the whole of it, as it is drawn: a LINE for each piece would start the
            // pattern anew. The text's marks stay LINEs, by which drawing the block finds where
            // the text's background goes (`starts_text_marks`).
            [_, _, _, ..] if !g.text_marks.contains(&i) => vec![entity(EntityKind::LwPolyline(LwPolyline {
                vertices: l.iter().map(|p| PolyVertex::new(*p)).collect(),
                closed: false,
                const_width: 0.0,
                elevation: 0.0,
                plinegen: true,
            }))],
            _ => l
                .windows(2)
                .filter_map(|seg| match seg {
                    [a, b] => Some(entity(EntityKind::Line(Line { a: a.to3(0.0), b: b.to3(0.0) }))),
                    _ => None,
                })
                .collect(),
        }
    };
    // The text's marks (arc length symbol, DIMINSPECT frame) go after the text background.
    for (i, l) in g.lines.iter().enumerate().filter(|(i, _)| !g.text_marks.contains(i)) {
        out.extend(line_entities(i, l));
    }
    for t in &g.fills {
        if let [a, b, cc] = t.as_slice() {
            out.push(Entity {
                handle: Handle(0),
                common: dim_c.clone(),
                kind: EntityKind::Solid(Solid { corners: [a.to3(0.0), b.to3(0.0), cc.to3(0.0), cc.to3(0.0)] }),
            });
        }
    }
    // DIMTFILL 2: the text background in DIMTFILLCLR, under the text and its marks (SOLID
    // corners go 1, 2, 4, 3).
    if style.text_fill == 2
        && let [p0, p1, p2, p3] = g.text_fill.as_slice()
    {
        out.push(Entity {
            handle: Handle(0),
            common: in_color(style.text_fill_color),
            kind: EntityKind::Solid(Solid { corners: [p0.to3(0.0), p1.to3(0.0), p3.to3(0.0), p2.to3(0.0)] }),
        });
    }
    for (i, l) in g.lines.iter().enumerate().filter(|(i, _)| g.text_marks.contains(i)) {
        out.extend(line_entities(i, l));
    }
    // The text, and the part after `\X` below the dimension line as a second MTEXT, as AutoCAD
    // writes it (#1055).
    // The text above keeps its formatting codes (#2854). The part below is plain text: its
    // braces and backslashes are written as the characters they are, and a line break as `\P`,
    // or MTEXT would read them as formatting.
    let above = (!g.value.is_empty()).then(|| (g.mtext_contents(), g.text_pos));
    let below = g.below.iter().filter(|(t, _)| !t.is_empty()).map(|(t, at)| (DimGeometry::mtext_plain(t), *at));
    for (contents, at) in above.into_iter().chain(below) {
        out.push(Entity {
            handle: Handle(0),
            common: text_c.clone(),
            kind: EntityKind::MText(MText {
                insert: at.to3(0.0),
                height: g.text_height,
                width: 0.0,
                attach: 5,
                rotation: g.text_angle,
                style: style.text_style.clone(),
                contents,
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: None,
            }),
        });
    }
    out
}
