---
name: cadcraft-drafting
description: Create, inspect, dimension, edit and export CAD drawings with CADCraft CLI or MCP. Use for drafting geometric parts, simple floor plans, layer organization, and changes to existing DXF or DWG files that need geometric and visual verification.
---

# Draft with CADCraft

Use CADCraft's documented commands rather than generating drawing bytes yourself.
This skill requires an installed CADCraft CLI or a connected CADCraft MCP server.

## Choose an entry point

- Use MCP for iterative work on one drawing: it retains the drawing between calls,
  returns object handles, and can render a preview. First call `agent_folders {}` and
  confirm the input and output folders are authorized for this task.
- Use `cadcraft-cli run` for a reproducible batch of structured commands, or
  `cadcraft-cli info` / `convert` for inspection and conversion.
- Use an explicitly headless MCP session for a new, independent drawing. Configure
  the MCP client's stdio server to run the following command, substituting existing
  directories approved by the user (use full paths):

  ```sh
  cadcraft-cli mcp --headless --automation-read-root /project/in --automation-write-root /project/out
  ```

- To work on the user's open drawing, use the launcher-managed CADCraft MCP connection
  and check the folders under **Options > AI Agents**. Do not change these settings
  yourself. Do not work around refused paths or use an unrestricted control connection.
- If tool or command availability differs from these examples, consult `list_commands`
  in MCP or `cadcraft-cli commands` in a terminal, and the installed version's help.
  A command being available interactively does not guarantee that it is headless.

## Plan before drawing

1. Establish the intended units, origin, dimensions, coordinate system, layer names,
   and deliverable format. The examples below are 2D model-space drawings in
   millimetres; do not assume an existing drawing uses those units.
2. Turn requirements into explicit coordinates, radii and lengths. Draw at full
   model size; use layouts and viewport scale for paper output rather than resizing
   model geometry to fit the paper.
3. Start a new drawing only when requested. For an edit, inspect the active drawing
   and its space before changing it. Retain current layers, styles and unaffected
   entities. Resolve ambiguous requirements rather than inventing measurements.
4. Give each operation a known target. Use actual entity handles from the current
   drawing for edits; do not reuse handles after switching drawings.

## Example: dimensioned plate (CLI)

From a dedicated project working directory, choose output names that do not exist
yet. Here a new 120 x 80 mm plate has a 12 mm hole centred at (30, 40).
The shell syntax is POSIX; in other shells pass each command and its JSON as
a single argument using that shell's quoting rules.

```sh
cadcraft-cli run --metric \
  --cmd 'layer.new {"name":"Outline","current":true}' \
  --cmd 'rectang {"p1":[0,0],"p2":[120,80]}' \
  --cmd 'circle {"center":[30,40],"radius":6}' \
  --cmd 'layer.new {"name":"Dimensions","current":true}' \
  --cmd 'dimlinear {"p1":[0,0],"p2":[120,0],"at":[60,-10]}' \
  --cmd 'drawing.inspect {"entities":true,"layers":true}' \
  --save plate.dxf --export plate.png

cadcraft-cli run plate.dxf --cmd 'drawing.inspect {"entities":true,"layers":true}'
```

Check the command results, warnings and exit status. Check the saved drawing for
a closed 120 x 80 outline, the hole location and radius, and a 120-unit dimension
below the plate on the Dimensions layer; then view the PNG. The outline and hole
are distinct closed curves, not a Boolean-subtracted solid.

## Example: a simple room outline (MCP)

The following are MCP tool names with JSON arguments, not commands to paste into
a shell. In a new session, make a 5000 x 4000 mm room outline and a dimension:

1. `new_drawing {"metric":true}`
2. `execute {"command":"layer.new","params":{"name":"Walls","current":true}}`
3. `execute {"command":"rectang","params":{"p1":[0,0],"p2":[5000,4000]}}`
4. `execute {"command":"layer.new","params":{"name":"Dimensions","current":true}}`
5. `execute {"command":"setvar","params":{"name":"DIMSCALE","value":50}}`
6. `execute {"command":"dimlinear","params":{"p1":[0,0],"p2":[5000,0],"at":[2500,-350]}}`
7. `inspect_drawing {"entities":true,"layers":true}`
8. `render {"fit":true}`

Choose the overall dimension scale to suit the drawing size. The new metric
room's ISO-25 style has 2.5 mm text and arrows at scale 1, which are too small
in a fitted room preview. `DIMSCALE` 50 enlarges them without changing the
measured length; the 120 x 80 mm plate above needs no such increase.

This is a room boundary, not a finished architectural plan. Wall thickness,
openings and other details need specified dimensions before adding them.

For changes to an existing drawing, use `open {"path":"/project/in/plate.dxf"}` instead
of creating a new one. For example, query `query_entities {"type":"Circle","layer":"Outline"}`
and identify the correct hole by its centre and radius. To move the hole 5 units in
X, call `execute {"command":"move","params":{"handles":["<actual handle>"],"delta":[5,0]}}`,
substituting the returned handle. Verify the new centre and unchanged radius
with another query, then render. Do not move all circles unless asked.

Prefer structured `execute` calls for exact parameters. Use `command_line {"text":"circle 30,40 6"}`
when a typed prompt workflow is needed; inspect its output and prompt before sending
the next answer. An empty text string acts as Enter, not as a no-op.

## Verify, revise and save

- Inspect counts, extents, layers and affected geometry, comparing them to the plan.
  When an inspection is limited, use filtered queries and page with `offset` and
  `limit` until the relevant entities are covered.
- View a render and check for misplaced objects, hidden geometry, overlapping
  dimensions and clipping. A picture alone does not prove geometric accuracy.
- Read tool errors, command-line output and any warnings or omissions
  (`skipped`, `readNotes`). If a response is lost, inspect the actual handles
  before retrying an edit; counts alone can stay unchanged even when objects move.
  Report unsupported or incomplete results rather than assuming success.
- Save only to a user-approved destination. Choose a new path by default, check it
  does not already exist, and do not overwrite the input without explicit permission.
  In MCP use `save {"path":"/project/out/room.dxf"}`, then optionally
  `save {"path":"/project/out/room.png"}` for an image export. Exporting an image does
  not save the drawing or clear its unsaved edits. Confirm the drawing file exists
  and, where safe, reopen or inspect it to check that the intended geometry survived.
- Return the deliverable paths, what was verified, and any limitations. A visually
  plausible drawing is not a certification of engineering or building-code compliance.

## References

Consult the current documentation for exact parameters and limitations:
[MCP tools and confinement](https://github.com/storytold/cadcraft/blob/main/docs/mcp.md),
[CLI arguments and exit codes](https://github.com/storytold/cadcraft/blob/main/docs/cli.md),
[scripts and command forms](https://github.com/storytold/cadcraft/blob/main/docs/customization.md),
and the [JSON control protocol](https://github.com/storytold/cadcraft/blob/main/docs/control-protocol.md).
