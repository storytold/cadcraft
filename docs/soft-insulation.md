# Soft insulation linetype

Load `SOFT_INSULATION_100` from the standard linetype library, or use the
`linetype` command with `{"load":"SOFT_INSULATION_100"}`. Its nominal height is 100 mm
at linetype scale 1 in a millimetre drawing (100/25.4 inches in an imperial drawing).
Both LTSCALE and the entity's linetype scale affect the height and repeat length.
For 140 mm insulation in a millimetre drawing, use an effective scale of 1.4.

## Original geometry

The earlier prototype used the contributor’s own temporary hand-drawn CAD sketch as a design reference; that working draft was not retained. The current SHP is a new mathematical construction with independently chosen dimensions, not measurements of a vendor linetype.
The shape is 400 vector units high (four units per millimetre at nominal scale).
Its half-circle caps have radius 65 and centres at heights ±135, staggered by
68 units. A 16-63-65 right triangle defines the entry and exit transitions; the
flanks from the centreline run 29 units backward and 119 units vertically.
Ordinary bulge and octant-arc instructions draw the rounded ends. The period is
136 units (34 mm at scale 1). The endpoints and their flank directions coincide
between successive cells, with no horizontal connector. Adjacent caps do not
intersect. These original proportions and the SHP are MIT OR Apache-2.0.

## Rendering and interchange

Each cell extends 31 vector units beyond its nominal period at both ends.
CADCraft centres whole cells with this clearance and draws the remaining end
tails on the centreline; they never extend past a straight open run's endpoints.
A short or sub-pixel run, a run beyond the placement budget, a coarse preview
without complex shapes, and a filled wide band use the continuous centreline
or band. Multilines and dimension strokes also use a continuous stroke.
Closed runs keep the insulation height while the horizontal periods fit the run.
As with other SHX linetypes, each shape is positioned rigidly along the run.
On a bend, a short stroke connects the start of each shape to the centreline
at the corresponding cell boundary, so neighboring shapes meet without
warping the rounded profile. This is not an offset outline of an insulation
region; tight bends may still distort the overall appearance.

CADCraft embeds the actual compiled shape file, on native and web builds. The DXF
linetype uses a normal SHX shape reference, not a private entity or a fictitious
font. DXF does not embed that file. When sharing a drawing with another CAD program
that supports SHX linetypes, provide this exact support file alongside the drawing
or in that program's configured shape search path. Drawing saves and drawing
bytes returned through automation report this requirement when the shape
is referenced, including by a loaded but unused linetype. No support file
is written implicitly. The sample drawings do not load this linetype.

The exact support file and its editable source:

- [cadcraft-soft-insulation-loop.shx](../crates/fonts/src/shx/cadcraft-soft-insulation-loop.shx)
- [Editable original SHP source](../crates/fonts/src/shx/cadcraft-soft-insulation-loop.shp)

The SHX is generated from the SHP by the existing `craft_shx::compile` implementation
at the repository's pinned dependency revision; a regression test checks that the
source compiles to the embedded bytes. No other shape/font is required by CADCraft.
Other CAD programs have not been tested for visual equivalence; their ordinary
SHX endpoint and corner placement rules may differ.
