# Behaviour specification: a point on the layer `Defpoints`

Issue: #3159. This page describes behaviour only: what a user of AutoCAD 2022 sees, and what CADCraft should do.
It contains no implementation and is meant to be implemented by someone who has not seen an implementation of it
(AGENTS.md rule 23).

## Words

- **Point**: a POINT object.
- **Loose**: not a part of a block. A loose object sits directly in model space or in a layout.
- **In a block**: a part of a block definition, seen through a block reference or through a dimension (a
  dimension shows its picture through a block of its own, and its definition points are points on `Defpoints`
  in that block). "At any depth" means the block may itself be referenced from inside another block.
- **Off**: the layer is turned off. **Frozen for the drawing**: frozen in the layer list. **Frozen in the
  viewport**: frozen only in one layout viewport.
- **Selected**: taken by a pick on the object, a crossing window that reaches it, a window that holds it, a
  window polygon and a crossing polygon. **Snapped to**: found by object snap, Node for a point and Endpoint for
  a line.
- `Work` is any ordinary layer that is on, thawed and unlocked.

## The observed rule

1. **A point on `Defpoints` behaves as if it were on layer `0`**, for whether it is drawn, in which colour,
   whether it is selected and whether object snap finds it.
   - Loose: the state of layer `0` decides. `Defpoints` being off, or frozen in the viewport, changes nothing.
   - In a block, at any depth: it follows the layer of the reference that holds it, exactly as a part on layer
     `0` does. A reference on `Work` keeps the point whatever the state of `Defpoints` and of layer `0`.
   - Its colour ByLayer is the colour of layer `0` when loose, and of the reference's layer in a block. It is
     never the colour of `Defpoints`.
2. **Exception, frozen for the drawing.** A loose point on `Defpoints` is not selected and not snapped to while
   `Defpoints` is frozen for the drawing. (It is still drawn there.) In a block the point stays with its
   reference in that state too.
3. **Exception, lock.** A lock goes by the point's own layer. With `Defpoints` locked the point cannot be
   erased; with layer `0` locked it can.
4. **Everything else on `Defpoints` follows `Defpoints`** like any layer: a line, a circle, a text, a block
   reference, a dimension. The rule above is for points only.
5. The rule goes by the layer's name whatever its letter case.

## Cases checked

### Loose objects

Checked in model space on the Model tab, and through a layout viewport both from inside the viewport and from
paper space. "yes" means selected by every method listed under "Selected" and snapped to; "no" means neither.

| Layer state | Point on `Defpoints` | Line on `Defpoints` | Point on `0` |
|---|---|---|---|
| nothing off or frozen | yes | yes | yes |
| `Defpoints` off | yes | no | yes |
| `Defpoints` frozen in the viewport | yes | no | yes |
| `Defpoints` frozen for the drawing | no | no | yes |
| `Defpoints` locked | yes | yes | yes |
| `0` off | no | no ¹ | no |
| `0` frozen in the viewport | no | yes | no |
| `0` frozen for the drawing | no | no ¹ | no |

¹ A second oddity, separate from the rule for points: a loose object on `Defpoints` that is not a point (a line,
a reference, a dimension) is not selected and not snapped to while layer `0` is off or frozen for the drawing.
With layer `0` off it is still drawn; with layer `0` frozen for the drawing it is not. In a block there is no
such effect.

### A point on `Defpoints` in a block

A pick or a crossing window on the point selects the object that holds it, Node finds the point, and a window
selects the object only if it holds the point too.

| The point is in the block of | The object is selected by the point |
|---|---|
| a reference or a dimension on `Work` | in every state of the table above, also with `0` frozen and `Defpoints` off together |
| a reference or a dimension on `0` | unless `0` is off, frozen for the drawing or frozen in the viewport |
| a reference or a dimension on `Defpoints` | where that object itself is selected: it follows `Defpoints`, and ¹ |
| a reference on `0`, inside a block referenced on `Work` | in every state |
| a reference on `0`, inside a block referenced on `0` | unless `0` is off, frozen for the drawing or frozen in the viewport |
| a reference on `Defpoints`, inside a block referenced on `Work` | unless `Defpoints` is off, frozen for the drawing or frozen in the viewport |

For a dimension the further checks were: a small crossing window on one definition point selects the dimension
and one of the same size beside the point selects nothing; a window that leaves a definition point out does not
select it and a window around everything does; a pick on the dimension line selects it.

### What is drawn

With the layers given different colours: the point is drawn in the colour of layer `0`, or of the reference's
layer in a block, in every "yes" cell tried, and is not drawn in the "no" cells tried, with one exception: with
`Defpoints` frozen for the drawing the loose point is still drawn.

A point on `Defpoints` is drawn as a single dot whatever the point style (PDMODE) is. A point on another layer
is drawn in the point style.

### Other things checked

- **Select All** goes by the object's own layer being thawed, for every kind of object: it takes what is on a
  layer that is off or locked, takes a point on `Defpoints` with layer `0` off or frozen, and leaves that point
  out with `Defpoints` frozen in the viewport. So it can differ from a pick in both directions.
- **A fence** across the point takes it where a pick does.
- **Erase** after a pick on the loose point with `Defpoints` off erases it.
- **Extents.** A loose point on `Defpoints` counts in the drawing's extents in every state tried, also while
  `Defpoints` is frozen for the drawing, where it is not selected: the extents and selection gave different
  answers there. A referenced
  block counts all its parts whatever the state of the parts' layers; only the reference's own layer being
  frozen takes it out.

## Expected results in CADCraft

Required:

- **E1.** A loose point on `Defpoints` is drawn, selected (pick, crossing window, window, both polygons) and
  snapped to (Node) exactly where a point on layer `0` in the same place would be, in every row of the first
  table except "`Defpoints` frozen for the drawing". This holds on the Model tab, inside a layout viewport and
  from paper space through a viewport, including a viewport that freezes `Defpoints`.
- **E2.** A point on `Defpoints` in a block is drawn, selects its reference or dimension and is snapped to
  wherever a part on layer `0` of the same block would, at any depth, as in the second table. In particular a
  dimension read from a file that is itself on layer `0` or on `Work` can be picked by a definition point while
  `Defpoints` is off or frozen. A dimension that is itself on `Defpoints` follows `Defpoints` (E7).
- **E3.** A window selects a reference or dimension only if it also holds its points on `Defpoints` that are
  shown by E2.
- **E4.** The point's ByLayer colour is the colour of layer `0` when loose and of the reference's layer in a
  block.
- **E5.** With `Defpoints` frozen for the drawing a loose point on it is not selected and not snapped to.
- **E6.** A lock goes by the point's own layer: `Defpoints` locked protects the point, layer `0` locked does
  not.
- **E7.** Every other object on `Defpoints` keeps following `Defpoints`. Whether the second oddity (¹) is part
  of E7 is the choice C2. With C2 adopted E7 excludes it: a loose line, reference or dimension on `Defpoints`
  goes by `Defpoints` alone, and is selected and snapped to wherever the state of `Defpoints` allows it, also
  while layer `0` is off or frozen. With C2 rejected E7 includes it: such an object is not selected and not
  snapped to while layer `0` is off or frozen for the drawing, as observed.
- **E8.** The answers agree with each other: what the view shows, what a selection takes, what is highlighted
  as selected, where grips appear and what object snap finds must not disagree about the same point in the same
  state. One state is excepted until C1 is decided: the loose point while `Defpoints` is frozen for the drawing,
  which AutoCAD draws but does not select or snap to (E5). With C1 adopted it is not drawn there, and this
  exception for the loose point disappears; with C1 rejected it is drawn there, and that drawn point is an
  allowed disagreement.
  Select All is the other place a choice decides: with C4 adopted it takes what a pick takes and E8 covers it;
  with C4 rejected it goes by the object's own layer being thawed, as observed, and may then differ from a pick
  on such a point in both directions.

Choices proposed on the issue; the maintainers may decide otherwise:

- **C1.** With `Defpoints` frozen for the drawing, CADCraft also does not draw the loose point (AutoCAD still
  draws it), so that an object that cannot be selected is not shown.
- **C2.** The second oddity (¹) is not copied: a loose line, reference or dimension on `Defpoints` goes by
  `Defpoints` alone.
- **C3.** Drawing the point as a single dot instead of in the point style is a separate change (see #3567).
- **C4.** Select All keeps taking what a pick can take.
- **C5.** The extents keep leaving out what is on a frozen layer, apart from what E2 now shows.

## Not observed

Plotting of such a point (plot layer, named plot style, "do not plot"); a point on `Defpoints` with a colour of
its own; a layer of an external reference named `X|Defpoints`; commands that act on the layer of a picked object
(isolate, turn off or freeze the picked object's layer, make it current); grips; the fade of objects on a locked
layer; implied, Previous and Last selection.

## How it was observed

AutoCAD 2022 was used as a black box, on drawings made for this purpose and driven by scripts: selection by
point, window, crossing window, fence and both polygons; object snap; an image export of the view for what is
drawn; the drawing's extents after zooming to them; ERASE for the locks. Nothing was read from the program's
install, and no file made by it is in the repository.

Provenance: the observations were made from 2026-11-12 to 2026-11-16 by an AI agent session run by the
contributor who opened #3159, before AGENTS.md rule 23 was added. That session also wrote an implementation,
which is not part of this page and which an implementer of this page should not read.
