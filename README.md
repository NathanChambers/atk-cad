# atk-cad

Read the [authoring workflow](docs/workflow.md) or request `{"command":"help","topic":"workflow"}` in the tool.

Build dimensioned solid parts with an agent. Export a STEP solid for CAD exchange and a dimensioned engineering sheet for review or printing.

## Editing in context

Use `query_surroundings` on an assembly to find neighbours of a leaf placement. For example, in the FSAE rolling assembly send

```json
{"command":"query_surroundings","placement":"rc-fl/hub","within":["rc-fl/wheel"],"radius_mm":80}
```

Omit `within` to search the assembly. The result reports tessellated solid distances at the selected pose. Check interference separately because contact and penetration can both have zero gap. This query does not sweep motion.

To cut several holes on an existing plate in one edit, send

```json
{"command":"pattern_holes","pattern":{"prefix":"bolt","count":4,"axis":"z","center_mm":[0,0],"span_mm":[-1,11],"bolt_circle_mm":60,"diameter_mm":5}}
```

The centre coordinates use YZ for X, ZX for Y and XY for Z. The optional `start_deg` defaults to zero. The cuts persist as independent operations named `bolt-1` through `bolt-4`. Edit one with

```json
{"command":"patch_solid","response":"changes","operations":[{"action":"update","id":"bolt-1","changes":{"tool":{"diameter_mm":6}}}]}
```

`patch_solid` and `patch_assembly` default to `full`. Use `changes` for edited fields and IDs or `minimal` for a save acknowledgement. The pattern command defaults to `changes`.

## What you can do

- Build editable solids and dimensioned parts.
- Assemble parts, measure fits and clearances, and inspect motion.
- Export STEP solids, SVG engineering drawings, and STL meshes.

## Install

Install a stable Rust toolchain. From the atk-cad source checkout, run:

```sh
cargo install --path . --locked
```

Cargo installs `atk-cad-cli` for your agent and `atk-cad` for the browser viewer. Both go in Cargo's bin directory, usually `~/.cargo/bin`.

## Use with an agent

Add the [`atk-cad` skill](.agents/skills/atk-cad/SKILL.md) using your agent's skill installation instructions. Open the agent in your project directory and give it a task.

> Model a stepped mounting bracket, then export a STEP solid and a dimensioned drawing.

## Open the viewer

Run `atk-cad` from your project directory and open the printed URL. Pass `--session ID` to open a specific part or assembly.

Use the folder button or Ctrl+P to open the project browser. Browse folders, search by model name or session ID, and narrow results by asset type. Switch between CAD thumbnails and a compact list. Use the arrow keys and Enter to open a search result. Select a placement under **Used in** to open its assembly and center the placement in the viewport.

Select a model and use **Move to folder** to organize it. Enter a path such as `Parts/Fasteners` to create the folder as part of the move. Clear the path to move the model to **Unfiled**. Parent folders include their descendants. Folder assignments leave the session ID and assembly placements intact.

Use **Move to Trash** on a workspace to take it out of the active library. Active assembly references block the move. To recover a workspace, open **Trash**, select it, and click **Restore workspace**. Restore dependencies first when recovering a subassembly or assembly. Trashing retains the model, folder assignment, and any exports stored in the session directory.

Drag the 3D view to orbit, right-drag or Shift-drag to pan, and scroll to zoom. When the viewport has keyboard focus, use Shift with the arrow keys to pan. Use Fit to recenter the workspace and reset zoom. Choose an orthographic isometric, front, top, or right view from the header, or use Perspective to switch projection while keeping the current angle. Open the engineering drawing with the sheet icon. It shows the current part over the 3D view.

The viewer follows saved model changes. Export STEP and SVG files through the CLI or MCP. The 3D view requires WebGL.

Use `--port PORT` to choose a fixed port. The default is an available localhost port.

## Create and export a part from the CLI

Run this PowerShell quickstart from the atk-cad source checkout after installing the tools. It copies the bracket into a temporary CAD project.

```powershell
$project = Join-Path ([System.IO.Path]::GetTempPath()) ("atk-cad-bracket-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $project | Out-Null
$recipe = (Resolve-Path ./tests/fixtures/stepped-bracket.json).Path
atk-cad-cli --project $project --session bracket --file $recipe
'{"command":"export_step"}' | atk-cad-cli --project $project --session bracket
'{"command":"export_drawing"}' | atk-cad-cli --project $project --session bracket
atk-cad --project $project --session bracket
```

The session directory `.cad/session-bracket` contains `part.json`, `part.step`, and `drawing.svg`. Open the STEP in a CAD application and the SVG in a browser or vector editor. Print on A4 landscape at 100% to preserve the drawing scale.

## Commands

| Command | Input | Result |
| --- | --- | --- |
| `set_part` | `part.name`, `part.profile_mm`, `part.height_mm`, optional `part.through_holes` and `part.components` | Validates and saves the base extrusion and any component bodies. |
| `inspect` | | Returns the saved part and its overall XYZ dimensions in millimetres. |
| `list_sessions` | | Lists saved session IDs in the current project. |
| `list_folders` | | Lists folder assignments and unfiled sessions. |
| `set_folder` | `folder` | Moves the current saved model to a folder. Pass an empty string for Unfiled. |
| `trash_workspace` | | Moves the current session to Trash when it has no active assembly references. |
| `list_trash` | | Lists workspace sessions in Trash. |
| `restore_workspace` | | Restores the named session from Trash when its ID is available and its references resolve. |
| `list_elements` | | Lists the base, through holes, and component bodies with IDs and XYZ bounds. |
| `inspect_element` | `id` | Returns one element's dimensions, bounds, and geometry. |
| `measure_elements` | `from`, `to` | Returns axis-by-axis center and edge offsets, gaps, and overlaps between two element bounds. |
| `list_features` | | Lists measurable features and their available dimensions in the source part. |
| `measure_features` | `from`, `to` | Measures a pair of feature IDs returned by `list_features`. |
| `export_step` | Optional `output_path` | Writes the source part as STEP AP214. The default filename is `part.step`. |
| `export_drawing` | Optional `output_path`, `section_feature`, `include_part_spec` | Writes a profile-part or tube drawing, or a section through a named coaxial subtraction. The default filename is `drawing.svg`. |
| `set_solid` | `solid.name`, `solid.base`, `solid.operations` | Saves an editable construction with one closed shell. |
| `boolean_solid` | `op`, `other_session`, optional `id`, optional `padding_mm` | Appends a union, subtraction, or intersection with an embedded snapshot of another constructed solid. |
| `refresh_boolean_operand` | `id`, optional `other_session` | Replaces the operand snapshot of a named Boolean operation with its current source recipe. |
| `inspect_boolean_operands` | Optional `project_wide` | Reports changes to direct source recipes used by embedded Boolean operations. |
| `tube_cut_list` | — | Lists round-tube blanks from a solid or nested assembly, including developed lengths for bent tubes. |
| `check_weld_fit` | `fit.pairs`, `fit.search_mm`, optional `fit.pose` | Reports the minimum modeled surface gap and intersection volume for named solid placement pairs. |
| `trim_to_datum` | `id`, `host_session`, `datum`, `offset_mm`, `keep_normal_side` | Create or refresh a cut through a named host plane in a shared frame. |
| `mirror_solid` | `source_session`, `name`, `plane_origin_mm`, `normal`, `thread_hand` | Reflect a constructed solid recipe into the active session with an explicit thread callout convention. |
| `cope_tube` | `id`, `host_session`, `radial_allowance_mm` | Cuts a straight tube against the outside envelope of a linked cylindrical host. |
| `set_tube_stock` | `stock` | Adds or updates shared tube stock definitions and validates affected parts before saving. |
| `list_tube_stock` | — | Lists the project's shared tube stock definitions. |
| `pad_solid` | `padding_mm` | Applies a uniform outward offset to the current constructed solid and preserves its recipe inside the new base. |
| `list_parameters` | | Lists project parameter definitions and their resolved values. |
| `set_parameters` | `parameters` | Adds or updates shared project parameters and validates the dependent solids before saving. |
| `set_nodes` | `nodes_mm` | Adds or moves named project nodes and validates changed solids before saving. |
| `list_nodes` | — | Lists project node IDs and coordinates. |
| `set_assembly` | `assembly.name`, `assembly.items`, optional `joints`, `pose`, `checks` inside `assembly` | Saves the full assembly in one request. |
| `set_joint` | `joint` | Adds or updates a hinge or slide for a direct assembly item. |
| `set_pose` | `pose` | Updates the saved positions of the named joints. |
| `set_check` | `id`, `steps` | Saves or replaces a named assembly check. |
| `run_checks` | Optional `id` | Runs one named check or all saved checks and reports pass or fail without saving a pose. |
| `check_assembly_clearance` | Optional `pose`, `scopes` | Checks placed assembly parts for positive-volume intersections at a pose. |
| `check_motion` | `joint`, optional `pose` | Samples reachable travel from a pose and reports the limiting contacts. |
| `patch_solid` | Optional `base`, `operations` | Edits base fields and adds, updates or removes operations by ID. |
| `patch_assembly` | `items` | Adds, updates or removes placements by ID. |
| `trace_parameter` | `name` | Reports authored expressions using a parameter directly or through another parameter. |
| `check_interference` | `other_session` | Compares the current constructed solid with another session from the same project, in the shared XYZ datum. |
| `list_fasteners` | | Lists embedded metric fastener sizes by standard. |
| `inspect_fastener` | `size` | Returns nominal clearance hole diameters and socket head dimensions where available, with source references. |
| `check_fastener_join` | `join` | Checks a socket head screw against clearance and receiver bores in saved constructed parts. |
| `export_stl` | Optional `flip` and `output_path` | Writes a constructed solid in millimetres with its bottom at Z = 0. The default filename is `part.stl`. Set `flip` to `true` to rotate the part around X. |
| `export_render` | Optional `placements`, `assembly_frame`, and `output_path` | Writes a transparent 1040 × 780 isometric PNG. The default filename is `render.png`. |
| `help` | Optional `topic` | Lists command schemas or returns the schema for one command. |
| `batch` | `commands` | Runs a list of native commands in order in the current session. |
| `project_batch` | `commands` of `{session, request}` | Runs native commands across sessions of the same project and stops at a failed command or saved check. |

List profile vertices in perimeter order, starting at any vertex and using either winding. Closure is implicit. A profile supports 3 to 24 straight-sided vertices and may be concave. Each vertex must form a corner, and the boundary must be simple. The model extrudes the profile from Z = 0 along +Z. Coordinates are in millimetres with up to three decimal places and magnitudes up to 100,000. The height must be positive. Part names use 1 to 48 printable ASCII characters excluding backslashes.

Each entry in `through_holes` has `center_mm: [x, y]` and `diameter_mm`. Through holes must fit inside the base without touching one another or the outer profile. The solid and STEP export approximate each hole using 32 straight segments. The engineering sheet shows the nominal holes as circles.

Each entry in `components` has a `name`, `min_mm: [x, y, z]`, and `max_mm: [x, y, z]`. These axis-aligned boxes share the base datum and appear as separate bodies in the 3D viewer and STEP export. Use them for component envelopes. The `inspect` command reports the combined XYZ size and solid count.

Extremely thin or nearly coincident features can fall below the tolerances of the receiving CAD application.

## Record a part specification

To import one closed supplier STEP solid, set `ATK_CAD_PVPYTHON` to the absolute path to ParaView 5.13's `pvpython` executable with its OCCT reader. The provider is needed only at import time. ParaView tessellates the faces and converts the STEP file's declared length units to millimetres. Open or inspect the saved part without the original STEP file or the provider.

```json
{"command":"import_step","source_path":"supplier/bearing.step","name":"Bearing",
 "units":"step_context","rotation_deg":[0,0,90],"translation_mm":[0,0,0]}
```

The path is project-relative or absolute. Rotation uses X, then Y, then Z, as for an assembly placement. Translation is optional and is applied last. The command stores the tessellated geometry, SHA-256 of the imported bytes, source filename and transform in the part recipe. Open, disconnected, or multiple solid outputs are rejected. Geometry is tessellated at 0.05 mm linear deflection. Use an envelope with a specification for source material without usable solid geometry.

Use `set_part_spec` in an existing part or solid session to record manufacturing and supplier information. The command replaces the specification for that session. Use `part_report` to reopen it. Existing models return a null specification until one is saved.

```json
{"command":"set_part_spec","spec":{
  "representation":"envelope",
  "supplier":{"manufacturer":"Example","part_number":"BRG-17","revision":"B","source":"Supplier drawing BRG-17"},
  "mounting_datums":{"bore":{"kind":"axis","origin_mm":[0,0,0],"direction":[0,0,1]}},
  "critical_dimensions":{"seat":{"nominal_mm":17,"limits_mm":[17,17.02],"fit":"Slip fit","inspection":"Bore gauge"}}
}}
```

Use `representation: "envelope"` to identify simplified supplier geometry. The default is `modeled`. Optional `material` and `process` fields support custom parts. Mounting datums may be a point with an origin, an axis with an origin and direction, or a plane with an origin and normal. All origins use the source part datum. Dimension limits are absolute lower and upper values in millimetres. These entries record inspection intent independently of the geometry.

Use `place_by_datum` in an assembly session to add a direct part item where two named mounting datum origins coincide. Author both datums in their part specifications, using the part coordinates after applying any STEP import transform. Supply the new item's absolute X/Y/Z rotation to resolve orientation and roll.

```json
{"command":"place_by_datum","placement":{
  "id":"bearing","session":"supplier-bearing","source_datum":"bore",
  "target_item":"upright","target_datum":"bearing-seat-axis","rotation_deg":[-90,0,0]
}}
```

Datum kinds must match. Points use origin only, axes check their directions, and planes check their normals. Directions default to same and accept `"alignment":"opposed"` for matching opposite-facing datums. The target must be a direct part item. The command matches the target at its saved pose, rounds translation to the assembly's 0.001 mm precision, reports the remaining origin error, and saves an ordinary rigid placement. Edit or recreate the placement after changing its reference pose or datums.

## Query a part for enclosure design

Run these commands against a saved session. For example, the Raspberry Pi 4B model uses `base` for the PCB, `hole-1` through `hole-4` for mounting holes, and `component-1` for the Ethernet housing.

```powershell
$project = 'C:\path\to\your\saved\project'
'{"command":"list_elements"}' | & $cad --project $project --session raspberry-pi-4b-model
'{"command":"inspect_element","id":"hole-1"}' | & $cad --project $project --session raspberry-pi-4b-model
'{"command":"measure_elements","from":"base","to":"component-1"}' | & $cad --project $project --session raspberry-pi-4b-model
```

All coordinates use the saved model datum, with the base starting at Z = 0. Discover IDs again after reordering holes or components. A through-hole inspection includes its nominal XY center, diameter, and Z range.

Measurements are ordered X, Y, Z. The center and edge deltas subtract the corresponding `from` coordinate from the `to` coordinate. For example, a positive X value in `max_delta_mm` gives the overhang past the base's positive X edge when the base is `from`. `axis_gap_mm` is the separation of the two projected intervals. `axis_overlap_mm` is their shared length. Both are zero when the intervals touch. These compare axis-aligned bounds, so the results describe envelopes and nominal holes.

## Inspect feature dimensions

Choose **Inspect** or **Distance** from the viewer header. Click the active tool again to return to navigation. In an assembly, select a visible source part first. Move over the model to reveal nearby snap points and preview the associated feature. In **Inspect**, click a snap to pin the feature's dimensions.

In **Distance** mode, click one snap to start, then move to another point or edge for a live preview. Click again to pin the straight-line distance and the offsets along the source part's axes. Press Esc to clear the current measurement.

When the cursor nears an exact perpendicular point on a straight edge, Distance snaps to it and shows a right-angle marker. If the first point is on a straight edge, Distance can also snap to a point perpendicular to that starting edge.

In **Inspect**, Ctrl-click to add or remove features on the selected part. A regular click replaces the selection. Each selected feature shows its default value on the model. Select a dimension row to change the measurement shown for that feature.

The viewport also snaps to visible edges and corners of the finished model, including cutouts and recesses. General curve snaps follow the displayed mesh. Named CAD anchors, such as bore centers, still use their exact feature coordinates.

To measure the thickness of a flat part, use a side or angled view and snap to matching midpoints on the upper and lower straight edges.

The CLI and MCP use the same measurements as the viewer. Run `list_features` in the source part to discover its overall envelope, straight edges, bores, and other supported geometry. Profile parts also expose component bounds. Constructed parts can expose rounded base corners, cylindrical bases, and raised cylindrical features. Run `measure_features` to compare two compatible features in the same source part.

Each feature includes an ID, a label, an anchor, paths in part coordinates, and its available dimensions. The optional `snap_points` and `snap_paths` list selectable CAD points and straight runs. A dimension includes its value in millimetres, witness endpoints, its source, and a reference feature ID when applicable. The overall envelope uses the full model bounds. A rounded base radius comes from the construction, and the exposed height of a raised feature is measured from where it emerges from supporting material.

```json
{"command":"measure_features","from":"hole-1","to":"hole-2"}
```

For a constructed solid, give a cylinder operation a stable `id` to keep its feature identity through operation reordering. On a subtraction, set `datum_refs` to choose design references for the hole offsets. Box bases provide `base-x-min`, `base-x-max`, `base-y-min`, and `base-y-max`. These references follow changes to the base dimensions. Use `solid.datum_edges` with an `id`, `from_mm`, and `to_mm` to define an explicit datum segment.

```json
{
  "op": "subtract",
  "id": "front-left-fastener",
  "tool": { "shape": "cylinder", "center_mm": [3.5, 3.5], "diameter_mm": 2.9, "z_mm": [-0.1, 2.5] },
  "datum_refs": { "x": "base-x-min", "y": "base-y-min" }
}
```

## Build and check a solid

### Share dimensions across solids

Use `set_parameters` to add or change project-wide values. Definitions can be numbers, references, or arithmetic. For example, define the lid seat and thickness once, then derive the lid's top:

```json
{
  "command": "set_parameters",
  "parameters": {
    "lid_seat_z_mm": 19.6,
    "lid_thickness_mm": 2.4,
    "lid_top_z_mm": { "expr": ["+", { "param": "lid_seat_z_mm" }, { "param": "lid_thickness_mm" }] }
  }
}
```

In `set_solid`, use `{"param":"lid_seat_z_mm"}` in a numeric field such as the tray's top Z or the lid's bottom Z. Expressions support binary `+`, `-`, `*`, and `/` and can be nested. Supply a partial map to change just one definition. atk-cad regenerates the active constructed solids against the proposed values before saving the update.

Open **Parameters** in the viewer header to read values and formulas. Select a parameter to find the parts that use it directly or through a formula. For supported box dimensions, the viewer highlights the geometry the annotation refers to. A direct face coordinate is shown relative to the part datum, and a thickness spans the two faces. Use CLI or MCP to change values. `inspect` returns evaluated dimensions and the authored `recipe` for an expression-backed solid. Existing numeric solids and assembly placements use their saved numbers.

### Share nodes across tubes and panels

Use `set_nodes` to define points in a shared construction datum. Each node ID contains 1 to 64 letters, digits, or hyphens. A solid recipe can use `{"node":"front-right"}` wherever it takes an XYZ point. Use the same node in more than one source session to move those features together.

```json
{"command":"set_nodes","nodes_mm":{
  "front-left":[0,0,0],"front-right":[80,0,0],
  "rear-right":[80,40,0],"rear-left":[0,40,0]
}}
```

Save these bases in separate `set_solid` sessions with `"operations":[]`. `round_tube` makes a hollow circular tube. `planar_panel` takes 3 to 24 ordered points with implied closure and centres the thickness on the loop plane.

```json
{"shape":"round_tube","start_mm":{"node":"front-left"},"end_mm":{"node":"front-right"},
 "diameter_mm":25.4,"wall_mm":1.6}
```

```json
{"shape":"planar_panel","loop_mm":[{"node":"front-left"},{"node":"front-right"},
 {"node":"rear-right"},{"node":"rear-left"}],"thickness_mm":2}
```

Place both sources in the shared datum. To move a point, send a partial `set_nodes` map such as `{"front-right":[100,0,0]}`. The update saves once after validating candidate geometry. An invalid panel loop or collapsed tube leaves the previous coordinates saved. Reload the assembly viewer to see the new geometry under the same placement IDs. Run any interference checks separately. The scalar parameter names starting with `node__` store the coordinates internally. Use `set_nodes` and `list_nodes` to work with them as points.

### Construct a solid

Use `planar_trim` to machine a face through a point. The tool keeps the material on the side the normal points toward. Use an `oriented_box` subtraction for a pocket in a local frame, with optional in-plane `radius_mm` for rounded corners. Its origin is the minimum local corner, its X and Y axes must be perpendicular, and its depth runs along their cross product. Both features accept shared datum points and numeric expressions.

Use `corner_chamfer` for a right-angle corner. Supply a point on the edge, two perpendicular inward face normals, and one setback along each normal. The resulting plane trims the whole solid, so use it where that plane should cut every intersection. For a bounded cut, use a separate subtraction tool.

`trim_to_datum` reads a plane from a host part specification. It stores the plane and source IDs on a trim operation. Use a shared model frame for both sessions. The signed offset follows the host plane's normal, and `keep_normal_side` selects which side of the resulting plane survives. Rerun the command with the same operation ID after changing the host plane to refresh the cut in its original sequence.

```json
{"command":"trim_to_datum","id":"seat-face","host_session":"bearing-cup",
 "datum":"seat","offset_mm":0.2,"keep_normal_side":false}
```

`mirror_solid` saves a reflected source recipe into a separate session. Shared parameter expressions continue to resolve in the project. Repeat the command to capture edits to the source recipe. Set `thread_hand` to `"preserve"` to retain the original rod thread callouts or `"reverse"` to swap left and right designations in `inspect`. Geometry uses cylindrical thread envelopes. Specify mounting datums separately for the mirrored session.

```json
{"command":"mirror_solid","source_session":"drive-link","name":"Mirrored drive link",
 "plane_origin_mm":[0,0,0],"normal":[1,0,0],"thread_hand":"reverse"}
```

`edge_chamfer` and `edge_fillet` cut a bounded span of a straight convex right-angle edge. Give the two end points on the edge and the two perpendicular inward face normals. The chamfer uses independent setbacks. The fillet uses a 24-segment quarter-circle cutter. Each affects only material inside the extruded cross-section between those end points and leaves planar runout ends.

```json
{"op":"edge_chamfer","id":"fork-entry","edge":{"start_mm":[0,0,2],"end_mm":[0,0,8],
 "inward_normals":[[1,0,0],[0,1,0]]},"setbacks_mm":[1,2]}
```

Use a short cylindrical subtraction for a circular spotface. Start its cut outside the mating surface and set the other endpoint at the required depth. Use the same axis in a coaxial profile when the spotface should share one operation with a pin bore.

```json
{"op":"planar_trim","id":"fork-face","origin_mm":{"node":"fork-face"},"normal":[0,1,0]}
{"op":"corner_chamfer","id":"entry-chamfer","origin_mm":[0,0,0],
  "inward_normals":[[1,0,0],[0,1,0]],"setbacks_mm":[2,3]}
{"op":"subtract","id":"wrench-pocket","tool":{"shape":"oriented_box",
  "origin_mm":{"node":"wrench-pocket"},"size_mm":[18,14,6],
  "x_axis":[1,0,0],"y_axis":[0,0,1],"radius_mm":2}}
```

Use a `stepped_rod` base for a straight rod or link with shoulders. Each of its named steps has a diameter and a signed axial span in millimetres. Enter the steps in axial order with adjacent endpoints. An optional finish records a grip or a thread callout.

```json
{"shape":"stepped_rod","origin_mm":[0,0,0],"axis":[1,0,0],"steps":[
  {"id":"left-end","span_mm":[-12,0],"diameter_mm":8,"finish":{"kind":"thread","designation":"M8 x 1.25","hand":"left","engagement_length_mm":9}},
  {"id":"tool-grip","span_mm":[0,24],"diameter_mm":12,"finish":{"kind":"grip","across_flats_mm":10,"clock_deg":0}},
  {"id":"right-end","span_mm":[24,48],"diameter_mm":8,"finish":{"kind":"thread","designation":"M8 x 1.25","hand":"right","engagement_length_mm":16}}
]}
```

Use this object as `solid.base` in `set_solid` or replace its `steps` array with `patch_solid`. `inspect` reports the authored recipe and evaluated geometry. A grip's optional `across_flats_mm` cuts two opposing flats over that step. It must be greater than zero and smaller than the step diameter. The flats are clocked around the rod axis with the same transverse reference as a tube end cut. `clock_deg` defaults to zero when a width is supplied. A grip without a width remains a round callout. Threads are specification callouts on cylindrical geometry, and engagement must fit within its step.

Use a `coaxial_profile` tool in a subtraction to create a stepped bore, counterbore or coaxial groove. Each named section has a diameter and a signed `span_mm` measured from `origin_mm` along the normalized `axis`. Adjacent or overlapping sections are allowed. Where they overlap, the larger diameter controls.

```json
{"op":"subtract","id":"bearing-bore","tool":{"shape":"coaxial_profile",
  "origin_mm":[0,0,0],"axis":[0,1,0],"sections":[
    {"id":"through","span_mm":[-1,31],"diameter_mm":20},
    {"id":"bearing-seat","span_mm":[22,31],"diameter_mm":32}
  ]}}
```

Section dimensions accept shared parameter expressions and the origin accepts a shared node. `inspect` shows the evaluated dimensions and the authored recipe. Section spans describe the cutting tool, which may extend past the part faces.

`{"command":"export_drawing","section_feature":"bearing-bore","output_path":"bearing-section.svg"}` exports a hatched section of the finished solid along the bore axis. The sheet lists each cutter diameter and span separately from the finished outline.

Set `include_part_spec` to `true` to add the saved material, process, supplier identification and dimensional inspection notes. These values come from the authored part specification. If the notes cannot fit the A4 sheet, export the section without notes and use `part_report` for the full specification.

Use shared stock when multiple pieces use the same material, condition and dimensions.

```json
{"command":"set_tube_stock","stock":{
  "TUBE-19":{"material_grade":"example grade","condition":"example condition","diameter_mm":19.05,"wall_mm":1.473}
}}
```

Then use `"stock_ref":"TUBE-19"` on each `round_tube` base in place of `diameter_mm`, `wall_mm` and inline `stock`. Stock updates flow through existing recipes, cut lists and drawings. An update that invalidates dependent geometry leaves the previous stock saved.

For a straight `round_tube` base, optionally provide `"stock":{"reference":"STOCK-ID","material_grade":"grade","condition":"condition"}`. Use `tube_cut_list` on a tube session or a weldment assembly of individually saved tubes. The report gives the nominal blank length along the centreline, the finished mesh's axial extent, and the authored end-cut settings. Tubes with Boolean operations list those operations for review.

For a tube with one planar bend, use `bent_round_tube` as the base. The corner is where the two straight centrelines would meet. The circular arc is tangent to both straight legs, and `bend_radius_mm` is its centreline radius.

```json
{"shape":"bent_round_tube","start_mm":[0,0,0],"corner_mm":[100,0,0],
 "end_mm":[100,60,0],"bend_radius_mm":20,"stock_ref":"TUBE-19"}
```

Each point can reference a shared node and the radius can use a parameter. Specify either `stock_ref` or `diameter_mm` and `wall_mm` as for a straight tube. The bend radius must exceed the tube's outside radius and leave a straight leg at each end. The cut list reports the tangent lengths, bend angle, arc length and nominal developed blank length. The geometry assumes a constant round section, and the blank length excludes process allowances for stretch, springback and trimming. The tube has square ends before any added solid operations.

Add `start_cut` or `end_cut` to the tube base to trim the square blank. For example, `"start_cut":{"setback_mm":10,"angle_deg":45,"clock_deg":0}` positions the cut plane 10 mm inward at the tube centreline and tilts it 45 degrees from square. Use zero degrees for a square trim. Clocking defaults to zero. The reference direction is the cross product of global Z and the start-to-end axis, using global Y for a near-vertical tube. Positive clocking rotates toward the tube-local up direction. The plane must fit inside the blank, and two planes must leave a full cross-section between them.

Run `export_drawing` in an individual tube session for an A4 SVG sheet with tube-local elevation, plan and axial projections, stock notes, and the nominal blank length and modeled axial extent. The projections show the modeled silhouette. Use the source recipe for exact cut geometry.

For a fishmouth, place both source recipes in the same datum, then run `{"command":"cope_tube","id":"outboard-cope","host_session":"outboard-cup","radial_allowance_mm":0.2}` in the tube session. The cutter uses the untrimmed cylindrical outside envelope of the host base, with the allowance added to the radius. The host's bore, trims and other operations do not shape the cut. Use `inspect_boolean_operands` and `refresh_boolean_operand` to audit and refresh the linked snapshot after a host recipe edit.

Use `set_solid` with a starting primitive and an ordered list of `add`, `subtract`, and `intersect` operations. Boxes accept `min_mm` and `max_mm` XYZ coordinates and an optional `radius_mm` for rounded XY corners. Use a cylinder's `diameter_mm` with either `start_mm` and `end_mm` XYZ endpoints or `center_mm: [x, y]` and `z_mm: [bottom, top]` for vertical cylinders.

```json
{
  "command": "set_solid",
  "solid": {
    "name": "Housing tray",
    "base": { "shape": "box", "min_mm": [-2, -2, -2], "max_mm": [62, 42, 12], "radius_mm": 1 },
    "operations": [
      { "op": "subtract", "tool": { "shape": "box", "min_mm": [0, 0, 0], "max_mm": [60, 40, 13] } }
    ]
  }
}
```

With the tray selected, run `{"command":"check_interference","other_session":"board"}` to check for positive-volume overlap with a saved board at the same coordinates. Surface contact is permitted. `inspect` reports the tray bounds and volume. Constructed solids open in the viewer and export as faceted STEP and STL. STEP preserves the shared datum. STL shifts the part vertically onto the print bed. The element-query and engineering-drawing commands operate on profile-based parts.

### Build a shell from section curves

Use `section_shell` when a few section curves describe the surface. Supply the sections in order with the same number of XYZ points in every section. Corresponding points across sections define the longitudinal curves, so align them at the same features. The projected grid must cover a single region without folds or overlaps.

```json
{
  "command": "set_solid",
  "solid": {
    "name": "Raised cover",
    "base": {
      "shape": "section_shell",
      "sections": [
        {"id":"front-section","points_mm":[[0,0,0],[10,0,2],[20,0,0]]},
        {"id":"middle-section","points_mm":[[0,10,0],[10,10,4],[20,10,0]]},
        {"id":"back-section","points_mm":[[0,20,0],[10,20,2],[20,20,0]]}
      ],
      "subdivisions": [4,4],
      "thickness_mm": 1.2,
      "trim_ids": {"start":"front-trim","end":"back-trim","left":"left-trim","right":"right-trim"}
    },
    "operations": []
  }
}
```

`subdivisions` sets the number of segments per interval along each section and then between sections. Each value is 1–8 and defaults to 2. XY coordinates interpolate linearly, and heights use shape-preserving cubic interpolation through the supplied values. Thickness is measured along Z. Use `patch_solid` to edit the sections, subdivisions, thickness, or trim IDs. Sections and named trim boundaries of the base appear as sampled curves in `list_features` and the viewer. STEP and STL carry the faceted shell.

### Combine solids and add clearance

Open the target construction and name another constructed solid from the same project. Both constructions use their source XYZ coordinates. The `op` choices are `union`, `subtract`, and `intersect`. To cut a clearance cavity, pass the clearance as `padding_mm` and give the operation an `id` for later editing.

```json
{"command":"boolean_solid","op":"subtract","other_session":"hinge-pin","padding_mm":0.25,"id":"pin-clearance"}
```

To grow a solid, use `pad_solid` in its session.

```json
{"command":"pad_solid","padding_mm":0.25}
```

Padding is a uniform outward offset in millimetres, evaluated as a faceted solid. This rounds sharp exterior corners and reduces internal openings. Use a nonnegative number, a parameter reference, or an arithmetic expression. Zero keeps the same geometry. Each command validates the resulting closed solid before it saves.

`boolean_solid` embeds the operand's authored recipe. Later edits to the operand session leave the embedded recipe unchanged. Shared project parameters referenced inside it still resolve against the project's current values. `pad_solid` embeds the current recipe the same way. For direct authoring in `set_solid` or `patch_solid`, use `{"shape":"construction","solid":{...}}` to embed a recipe and `{"shape":"padded","source":{...},"padding_mm":0.25}` to pad any primitive. The `intersect` operation keeps the volume shared by the current construction and its tool. Bounds, the viewer, and exports use the resulting geometry.

New Boolean operations keep their source session and get an ID if one was omitted. Use `inspect` to find the ID, then refresh that operation explicitly:

```json
{"command":"refresh_boolean_operand","id":"pin-clearance"}
```

Use `{"command":"inspect_boolean_operands","project_wide":true}` to find embedded operands whose direct source recipes have changed. The report includes the target session and operation ID for refresh, and distinguishes missing sources from legacy snapshots with no source link. Shared parameter and node references already resolve against the active project values.

For an older named snapshot, pass `other_session` once to record its source. You can also use this field to select a replacement source. Refresh preserves the operation, its padding and expressions, and its position in the recipe. If the updated geometry fails validation, the saved solid stays as it was.

## Look up fasteners and check a join

`list_fasteners` and `inspect_fastener` work from any session, including one without a saved part. The embedded catalog covers the fine, medium, and coarse clearance hole series from [ISO 273:1979](https://www.iso.org/standard/4183.html), M1 through M150. It also covers coarse thread pitch and maximum plain and knurled socket head diameters for ten sizes from M1.6 through M12 from [ISO 4762:2004](https://www.iso.org/standard/34460.html).

```json
{"command":"inspect_fastener","size":"M2.5"}
```

Use `inspect` in each constructed part to identify the cylindrical subtraction in `solid.operations`. Reference each operation by its 1-based index. Both parts must use the same XYZ datum, with the clearance bore above the receiver along Z. The seat and interface are the underside of the screw head and the top of the receiver, respectively.

```json
{
  "command": "check_fastener_join",
  "join": {
    "size": "M2.5",
    "series": "medium",
    "clearance": { "session": "lid", "operation": 12 },
    "receiver": { "session": "tray", "operation": 20 },
    "seat_z_mm": 22,
    "interface_z_mm": 19.6,
    "screw_length_mm": 8,
    "min_wall_mm": 2
  }
}
```

The check compares the nominal clearance hole to the selected series and reports axis offset, radial clearance, support around the head, remaining wall next to each bore, and screw insertion and remaining depth. An interrupted or filled bore fails the geometry check. The receiver is modeled as a pilot bore. Choose the wall threshold and pilot diameter for the material, screw, and fabrication process. Confirm the printed fit and thread strength on the physical parts.

## View parts together in an assembly

Save the assembly in its own session. Each item has a unique `id` within its assembly, the `session` of an existing part, solid, or subassembly, and an optional display `label`. Reuse a part or subassembly by adding another placement. An assembly supports up to 32 direct items and 512 expanded placements. Cycles are rejected.

To author the entire assembly in one save, include any `joints`, `pose`, and named `checks` beside `items` in `set_assembly`. Individual edits remain available through `set_joint`, `set_pose`, and `set_check`.

```json
{
  "command": "set_assembly",
  "assembly": {
    "name": "Pi 4B enclosure assembly",
    "items": [
      { "id": "pi", "session": "raspberry-pi-4b-model", "label": "Raspberry Pi 4B" },
      { "id": "tray", "session": "pi-4b-enclosure-tray", "label": "Tray" },
      { "id": "lid", "session": "pi-4b-enclosure-lid", "label": "Lid" }
    ]
  }
}
```

Use `rotation_deg: [x, y, z]` to rotate around the source origin in X, then Y, then Z order. Use `translation_mm: [x, y, z]` to place that origin in the assembly. Subassembly placements move and rotate their entire branch. Both transforms default to zero, which keeps parts authored in the same datum aligned. Run `inspect` in the assembly session to see its direct references and placements. Run queries, edits, drawings, and exports in the individual source sessions.

The viewer remembers hidden placements per project and assembly in the current browser and viewer address. To make a reusable display group, hide its parts, expand **Display groups**, and use **Group hidden parts**. The group button shows or hides those placements together. Display groups only affect presentation, including when the same placements also belong to a subassembly.

Use one expression-backed source when parts share the same construction. For example, 124 mm and 116 mm wishbones can share a recipe for the same tube stock and bearing eyes while using separate pickup reaches. Define `arm_reach_mm` with `set_parameters` and reference it in the source recipe. Give each placement a stable ID and supply numeric `parameter_overrides` for the dimensions that differ.

```json
{
  "command": "set_assembly",
  "assembly": {
    "name": "Wishbone size variants",
    "items": [
      { "id": "upper", "session": "wishbone", "translation_mm": [0, 0, 100],
        "parameter_overrides": { "arm_reach_mm": 124 } },
      { "id": "lower", "session": "wishbone",
        "parameter_overrides": { "arm_reach_mm": 116 } }
    ]
  }
}
```

Dependent expressions are evaluated for each placement. Omitted parameters inherit the project values. Use `patch_assembly` with an `update` for the placement ID and the desired `parameter_overrides` map in `changes` to resize one numeric instance. Exporting the source session uses its own recipe and project values, so materialize an individual size in a source session if it needs a standalone manufacturing export.

### Datum-driven placements

Use `set_datums` to save named points and axes. A point can be a coordinate array, a named project node, or an alias of another point datum. An axis uses named start, end, and roll points. Its local +X points from start to end; the roll point fixes local +Y in their plane.

```json
{"command":"set_nodes","nodes_mm":{"frame-pickup":[120,0,0]}}
{"command":"set_datums","datums":{
  "outboard":{"kind":"point","position_mm":[0,0,0]},
  "inboard":{"kind":"point","position_mm":{"node":"frame-pickup"}},
  "roll":{"kind":"point","position_mm":[0,0,20]},
  "arm-axis":{"kind":"axis","from":"outboard","to":"inboard","roll":"roll"}
}}
{"command":"patch_assembly","items":[
  {"action":"update","id":"upper-arm","changes":{"datum_axis":"arm-axis","datum_parameters":{"arm_reach_mm":"arm-axis"}}}
]}
{"command":"set_nodes","nodes_mm":{"frame-pickup":[120,12,4]}}
```

Run each line as its own command or send them as a batch. In MCP, use the same tool names and fields without the `command` field. The example assumes the assembly has an `upper-arm` placement whose source uses the project parameter `arm_reach_mm`, with no numeric override for that parameter. A parameter can have one override, either numeric or datum-driven.

`datum_axis` supplies the placement frame in its parent assembly. Numeric rotation and translation are local offsets in that frame. `datum_parameters` binds source dimensions to named axis lengths on the 0.001 mm geometry grid. `list_datums` reports the authored definitions and full-precision resolved points, lengths, and frames. A solid recipe can also use `{"datum_ref":"arm-axis","field":"length_mm"}` directly as a geometry scalar.

Use `analysis_snapshot` to inspect resolved leaf paths, datum IDs, transforms, and source parameter values, and `check_assembly_clearance` to check those placements at the saved or supplied pose. The viewer shows the selected placement's bindings and resolved lengths in the Assembly panel. A saved datum edit updates the snapshot revision, so regenerate external results for the new inputs.

#### Reposition a damper between two mounts

The same pattern works for any component whose installed pose and length depend on two attachment points. In this example, the damper envelope starts at its local origin and runs along local +X. The frame and link mount datums define its ends. A third point fixes roll, and the placement uses the resulting axis for both its pose and installed length.

Run the following from the toolkit root. It creates a fresh temporary project.

```powershell
$cad = (Resolve-Path './atk-cad/target/release/atk-cad-cli.exe').Path
$project = Join-Path ([System.IO.Path]::GetTempPath()) ("atk-cad-damper-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $project | Out-Null

$fixture = @'
{
  "command": "project_batch",
  "commands": [
    {"session":"damper","request":{
      "command":"set_parameters","parameters":{"installed_length_mm":120}
    }},
    {"session":"damper-review","request":{
      "command":"set_nodes","nodes_mm":{
        "frame-mount":[0,0,0],"link-mount":[120,0,0],"mount-roll":[0,0,20]
      }
    }},
    {"session":"damper-review","request":{
      "command":"set_datums","datums":{
        "frame-eye":{"kind":"point","position_mm":{"node":"frame-mount"}},
        "link-eye":{"kind":"point","position_mm":{"node":"link-mount"}},
        "eye-roll":{"kind":"point","position_mm":{"node":"mount-roll"}},
        "damper-span":{"kind":"axis","from":"frame-eye","to":"link-eye","roll":"eye-roll"}
      }
    }},
    {"session":"damper","request":{
      "command":"set_solid","solid":{
        "name":"Damper envelope","operations":[],
        "base":{"shape":"cylinder","start_mm":[0,0,0],
          "end_mm":[{"param":"installed_length_mm"},0,0],"diameter_mm":18}
      }
    }},
    {"session":"damper-review","request":{
      "command":"set_assembly","assembly":{"name":"Damper mount review","items":[
        {"id":"damper","session":"damper","datum_axis":"damper-span",
          "datum_parameters":{"installed_length_mm":"damper-span"}}
      ]}
    }}
  ]
}
'@
& $cad --project $project --session damper-review --command $fixture
```

Compare the resolved placement before and after moving the link mount. The placement ID and source recipe stay the same. The local +X direction turns toward the new mount, the frame end remains at the origin, and the installed length changes from 120 mm to about 121.396 mm.

```powershell
& $cad --project $project --session damper-review --command '{"command":"analysis_snapshot"}'
& $cad --project $project --session damper-review --command '{"command":"set_nodes","nodes_mm":{"link-mount":[120,16,9]}}'
& $cad --project $project --session damper-review --command '{"command":"analysis_snapshot"}'
```

Open the `damper-review` session in the viewer, select the damper in the Assembly tree, and expand **Placement details** to inspect **Datum bindings**. The **Datums** panel lets you inspect the axis and its defining points. This example demonstrates a bound envelope. When authoring a mount interface, model the mating geometry and check alignment at both ends separately from interference.

Edit existing sessions by default. Use `patch_solid` or `patch_assembly` for localized changes, and keep operation and placement IDs stable when replacing a recipe. Use viewer display groups to organize inspection. Use a subassembly when several parts need a shared placement, motion, check, or reuse boundary.

### Move a lid or a slide

Author a joint on a direct assembly item. The axis and origin use assembly coordinates. The item's saved placement is its zero position. Use degrees for a `revolute` joint and millimetres for a `prismatic` joint.

```json
{"command":"set_joint","joint":{"id":"lid_hinge","item":"upper","kind":"revolute","origin_mm":[0,70,27],"axis":[-1,0,0],"limits":[0,105],"step":1}}
```

Run `check_motion` from the saved pose or pass a `pose` object of current joint positions. Other joints stay at that pose during the check. The returned range stops at the last checked clear position before the first sampled collision in each direction. Travel is sampled at the joint's step size. Thin collisions between samples may require a smaller step.

Open **Interact** in a joint-backed assembly. Click a joint's viewport node to activate it. Drag the active joint's handle along its guide or use the slider. Part selection is paused until you leave Interact. The viewer's pose is temporary. Use `set_pose` to save a pose.

### Check selected assembly placements

Use `{"command":"assembly_bom","placements":["lower-aft","lower-aft-pin-stack"]}` to list sourced hardware, custom parts and components with unknown procurement details. Omit `placements` for the full assembly. Nested groups include their descendants, and repeated or overlapping paths count each placement once. Rows group the same source session with equal parameter overrides and include the individual placement paths. Classification uses saved part specifications.

For a targeted clearance check, pass placement paths on both sides of `scopes`:

```json
{"command":"check_assembly_clearance","scopes":{
  "left":["frame/hoop","frame/bracket"],"right":["suspension","steering","driver"]
}}
```

Use the slash-qualified placement IDs returned by `analysis_snapshot`. A group path selects all its descendant leaves. Both lists must be nonempty. Repeated selections on one side count once, and any leaf selected on both sides is an error. Unknown paths are rejected. The check compares only cross-scope pairs and preserves the unscoped report's pair order and orientation. Supply `pose` as usual to override saved joint positions.

### Export an installed assembly section

To review an installed joint, export a section through its axis using selected assembly placement paths:

```json
{"command":"export_assembly_section","placements":["joint/clevis","joint/pin-stack"],
 "plane":{"origin_mm":[0,0,0],"axis":[1,0,0],"radial":[0,1,0]},
 "output_path":"joint-section.svg"}
```

`origin_mm`, `axis`, and `radial` use assembly coordinates. The radial direction sets the side of the axis shown above the centreline. Use an optional `pose` override just as with clearance checks. The SVG and command response identify each body and show the axial and radial bounds of its cut, measured from the supplied origin. A selected body outside the cutting plane is listed with no section bounds. Bounds describe the finished cut geometry and do not represent fit tolerances or clearance measurements.

Set `explode_axial_mm` to a map of selected leaf placement paths and signed display offsets, such as `{"joint/pin-stack/pin":-50,"joint/pin-stack/nut":20}`. The exploded sheet spreads the cut contours along the section axis and retains their assembled bounds in the measurements. The command also returns each applied display offset.

### Measure weldment fit-up

```json
{"command":"check_weld_fit","fit":{"pairs":[["fore-arm","bearing-cup"],["aft-arm","bearing-cup"]],"search_mm":3}}
```

List pairs of leaf placements in an assembly. Each pair may use nested placement paths and receives a geometric intersection volume and a minimum surface distance if it falls below the search limit. A null distance means no closer points were found within that range. Optional `pose` overrides use the same joint positions as a clearance check.

Use the two measurements together to distinguish overlap from separation. Minimum distance can be zero at a single point and does not quantify a continuous weld seam, contact area, consumables, process allowances, or acceptable weld fit-up.

### Measure an installed pin stack

```json
{"command":"check_joint_stack","stack":{
  "pin":{"placement":"joint/pin","thread_feature":"thread-envelope"},
  "stack":[
    {"id":"ear-1","placement":"joint/clevis","span_feature":"ear-1",
     "bore_feature":"pin-hole","support":true},
    {"id":"spacer","placement":"joint/spacer","bore_feature":"bore"},
    {"id":"ear-2","placement":"joint/clevis","span_feature":"ear-2",
     "bore_feature":"pin-hole","support":true}
  ],
  "locknut":{"id":"nut","placement":"joint/nut","bore_feature":"bore"},
  "projection_tolerances":{"tip_offset_mm":[-0.2,0.1],"locknut_face_offset_mm":[-0.1,0.4]}
}}
```

Order the members from the pin head toward the thread tip. By default the pin uses its base cylinder as its grip. Set `grip_feature` to use a named additive cylinder instead. The grip cylinder starts at the head bearing face and its endpoints set the direction for axial measurements. The named `thread_feature` is an additive cylinder representing the thread envelope.

The report measures each installed member using its finished solid's axial extent. Set `span_feature` to measure a named additive cylinder or planar panel, such as one ear on a shared clevis. A named span uses the authored feature before subsequent cuts. Optional `bore_feature` names a subtractive cylinder whose axis and nominal diameter are compared with the pin. Select two or more members with `support: true` to report the support gap, centre span, outer span and grip shortfall across the supports. The `pose` object inside the command's `stack` argument can override the root assembly's saved joint positions.

Positive seating gaps are axial separation and negative gaps are axial overlap. These estimates do not measure radial contact or prove physical seating. Thread projection is measured from the outer nut face to the thread envelope tip. Optional tolerances are independent signed deviations for those two axial endpoints. Without them the output gives nominal projection only. Thread-envelope overlap does not account for the thread form or prove usable engagement.

### Check straight withdrawal or tool access

```json
{"command":"check_service_access","access":{
  "moving":["joint/pin","joint/head-washer"],
  "obstacles":["joint/clevis","joint/bearing","frame/nearby-bracket"],
  "translation_mm":[-70,0,0]
}}
```

Select installed parts or modeled tool envelopes by full assembly placement path. The translation is in assembly coordinates and starts at the saved pose, with optional root joint overrides in `access.pose`. Include every fixed body that could block the action. To represent a prior removal, leave that part out of the obstacle scope. Multiple moving parts travel together.

The report checks the starting geometry and the continuous straight swept volume separately. It reports contact by placement, body, overlap volume, and assembly-space bounds. The swept overlap measures occupied volume along the whole path. It is not the instantaneous overlap at any single position. Include any required service allowance in the moving geometry. This check does not model rotation, compliance, wrench leverage, or omitted obstacles.

Use `access.pose_cases` to check named start poses in one request, such as `{"installed":{},"partially-withdrawn":{"withdraw":20}}`. Case positions override `access.pose` and the saved root pose. Each result includes the effective pose and individual blocker reports. The series is clear when every case clears.

An optional `access.initial_contacts` list describes specific allowed overlaps in the starting geometry:

```json
[{"id":"head-seat","moving":"joint/pin","obstacle":"joint/head-washer",
  "region_mm":{"min":[-26,-8,-8],"max":[-24,8,8]},"max_volume_mm3":3}]
```

Each rule names one pair of selected single-body leaves and a region in assembly coordinates. A rule allows only the portion of the starting intersection inside that box, up to the stated volume. The report distinguishes allowed, absent, and over-limit contacts. Intersections elsewhere on the same pair and newly occupied overlap from the sweep remain blockers.

### Render selected assembly components

Run `export_render` in the assembly session. Use placement paths from `analysis_snapshot`, including nested paths such as `front-frame/left-rail`. Selecting a group includes its descendants. Omit `placements` to render the whole model.

```json
{"command":"export_render","placements":["front-frame/left-rail","steering"],
 "assembly_frame":true,"output_path":"front-frame-review.png"}
```

Use `assembly_frame: true` for each selection in a comparison of the same assembly pose. The render keeps the full assembly's framing and draws only the selected components. By default each image fits the selected geometry. Relative output paths resolve from the project directory.

### Preview results from an external solver

Run `{"command":"analysis_snapshot"}` against a saved assembly through the CLI or MCP. It returns schema version `1`, the session and revision, units, parameters, joints, current joint positions, and leaf placements with stable IDs. Placement source sessions can be queried separately for modeled hardpoints and other features. Transforms map source-part coordinates to assembly coordinates. The three `axes` vectors are world directions of the source X, Y and Z axes, and `translation_mm` is the world position of the source origin.

Run `list_features` or `measure_features` with a `placement` ID in the assembly session to query evaluated features in that placement's source coordinates, including its parameter overrides. Use the placement transform from the snapshot to map those coordinates into the assembly.

The external solver owns its constraints and calculations. Use `register_kinematics`, `list_kinematics`, and `inspect_kinematics` through CLI or MCP to save and inspect runs in the [kinematics result format](docs/kinematics-results.md). In the assembly viewer, open **Kinematics**, select a run, then use its named poses, timeline, plot or sample table. A run from an older CAD revision retains its readings and diagnostics with geometry playback disabled.

Run the [external hinge example](tests/fixtures/kinematics/hinge_sweep.py) with a checkout-built CLI and a new temporary project directory to create a saved eight-sample sweep. Open the viewer on session `hinge-review`.

```powershell
$project = Join-Path ([System.IO.Path]::GetTempPath()) ("atk-cad-hinge-" + [guid]::NewGuid())
python ./atk-cad/tests/fixtures/kinematics/hinge_sweep.py --cli ./atk-cad/target/release/atk-cad-cli.exe --project $project
& ./atk-cad/target/release/atk-cad.exe --project $project --session hinge-review --headless
```

The original illustrative frame format below can be adapted by adding provenance, a sweep, explicit sample statuses, and declared series.

```json
{"schema_version":1,"session":"car","revision":"<copy from snapshot>","frames":[
  {"label":"Neutral","placements":{}},
  {"label":"Bump","placements":{"front-left/upright":{
    "axes":[[1,0,0],[0,1,0],[0,0,1]],"translation_mm":[720,610,205]
  }},"metrics":{"wheel_travel_mm":15}}
]}
```

### Save an assembly check

The `checks` object in `set_assembly` maps IDs to objects containing `steps`. To add or replace one check on an existing assembly, use `set_check`.

```json
{"command":"set_check","id":"open-and-remove","steps":[
  {"type":"clearance","name":"Closed clearance","pose":{"clip_release":0,"lid_hinge":0,"pcb_lift":0}},
  {"type":"motion","name":"Release the clip","joint":"clip_release","target":14},
  {"type":"motion","name":"Open the lid","joint":"lid_hinge","target":110},
  {"type":"motion","name":"Lift the board","joint":"pcb_lift","target":36}
]}
```

Each check begins at the saved assembly pose. A step's optional `pose` overrides the positions used for that step and the following steps. A passing motion step carries its target into the next step and checks the entire assembly for interference at the end pose. On failure, the check stops and reports the reached value, any blocking pair, and its overlap bounds. `run_checks` leaves the saved pose intact. A failing `run_checks` step stops a `project_batch` before later exports.

### Edit part of a saved recipe

`patch_solid` and `patch_assembly` accept an ordered list of patch records. Use `{"action":"append","value":{...}}` to add a record, `{"action":"update","id":"existing-id","changes":{...}}` to merge fields, and `{"action":"remove","id":"existing-id"}` to remove a named record. Updates preserve fields and expressions outside the patch.

`patch_solid` merges fields into the current base. To switch the base's `shape`, provide the complete replacement primitive.

Open the assembly from the project browser. Expand a subassembly to see its parts and select an item from the tree or viewport. Use the eye icon to toggle a part or branch. **Frame part** centers the view on the selected part or branch at the current zoom. **Open part** and **Open assembly** open the selected source in a separate tab. Visibility and selection are local to the assembly view. Saved source edits are picked up on refresh.

## CLI and MCP workflows

Run `atk-cad-cli --commands` to print the machine-readable tool catalog, or send `{"command":"help","topic":"set_solid"}` for one tool's schema. CLI input accepts a native JSON command through stdin, `--command JSON`, or `--file FILE` (also `--input FILE`). The CLI returns JSON and exits with status 1 on failure.

Pass a JSON array to the CLI, or use this native command:

```json
{"command":"batch","commands":[{"command":"inspect"},{"command":"export_step","output_path":"bracket.step"}]}
```

Batches accept 1 to 1024 commands in one session. Nested batches and entries without a command name are rejected before execution. During execution, a failure stops the batch. `failed_command` is the one-based index and `replies` contains the completed command results. Completed writes remain applied. Batch commands with known inputs and split the sequence when a later request needs a returned value. Pipe a JSON array to the CLI or use `--batch --input FILE`. The `--batch` flag requires array input.

Use `project_batch` to give each request its own session in the active project. For example, refresh a cut, run the assembly checks, then export the tray:

```json
{
  "command": "project_batch",
  "commands": [
    {"session":"tray","request":{"command":"refresh_boolean_operand","id":"lid-seat"}},
    {"session":"enclosure","request":{"command":"run_checks"}},
    {"session":"tray","request":{"command":"export_stl","output_path":"tray.stl"}}
  ]
}
```

Pass this object through stdin, `--input FILE`, or the MCP `project_batch` tool. Each step names its session and contains a single native request. Invalid step formats and nested batches are rejected before any command runs. A failed command or failed `run_checks` result stops the sequence. Completed replies identify their session and command. The batch reports `failed_command`, `failed_session`, and `failed_reply` for an execution failure so you can see where to resume. Earlier edits stay saved.

Pass `output_path` for a custom export destination. For a single CLI export you can use `--output FILE` instead. Relative destinations resolve from the project directory. The destination's parent directory must already exist. Use `.step` or `.stp` for STEP, `.svg` for drawings, and `.stl` for print files. When the path is omitted, exports go to the source session directory.

Add `--debug` to a CLI or MCP invocation to create a JSONL recording under `.cad/recordings/ID/`. The path is written to stderr. Use `atk-cad-cli --replay FILE` to read the recorded requests and replies without executing them.

Register the absolute path to `atk-cad-cli.exe` as a stdio MCP server and pass `--project <absolute-project-directory> --session <session-id> --mcp`. MCP exposes the same commands and session data as the CLI.

Use the tool name in `tools/call` and pass its fields in `arguments`. For MCP `batch`, pass `{"commands":[...]}` and include the `command` name in each entry. MCP returns the native reply as structured content and JSON text.

### Background editor jobs

Use `batch_submit` when an edit or export may outlast the client connection. Choose a stable job ID before submitting and use the same project and session for subsequent calls.

```json
{"command":"batch_submit","id":"bracket-export","commands":[{"command":"export_step","output_path":"bracket.step"}]}
```

Poll with `{"command":"batch_status","id":"bracket-export"}`. Add `"reply":1` to read the first command's saved reply. If submission times out, repeat the same ID and commands to retrieve the original job. Reusing an ID with different commands fails. The editor runs work through the normal CAD command dispatcher, including the existing project write lock. An editor process exit during work leaves the job interrupted. Check its receipts and saved model before submitting replacement work.

Use `editor_lease` with `action` set to `status`, `renew`, `pin`, `unpin`, or `close_when_idle`. Closing lets active work finish and preserves receipts. CLI and MCP use the same jobs and lease. The existing `batch` and `project_batch` commands return their synchronous replies.

## License

[MIT](LICENSE)

### Viewer context and snapshots

Open a saved model in the CAD viewer and select a placement or use Inspect, Distance, or Interact. Each viewer tab publishes its current context to a local temporary file. Use the same project path with the CLI or MCP:

```json
{"command":"list_viewer_sessions"}
{"command":"viewer_context","id":"VIEWER_ID"}
```

Omit `id` when exactly one viewer context is active. Otherwise, use the list to identify the tab by model session, mode, and last interaction. The context includes the camera, selected placement IDs, selected placement bounds, measurement references, mode, pose, section, and visibility. `in_view_placements` estimates viewport overlap from projected placement bounds. It does not determine occlusion.

Open **Snapshots** and choose **Save** to capture the current state. Leave the name empty to use a short automatic name such as **Snapshot 1**. Use **Copy** to paste the tool, name, and snapshot ID into an agent prompt. The panel also restores or deletes saved snapshots. Captures survive viewer restarts in `.cad/viewer-snapshots` and do not change geometry. Use `list_viewer_snapshots` and `viewer_snapshot` with an ID to read captures from the CLI or MCP. The CLI flags stale captures when the model or its parameter inputs change. Restore reapplies the camera, matching placements, presentation, and supported modes. Measurement references are recorded for queries.
## Edit a CAD snapshot in atk-mesh

From the toolkit root, build both tools and choose a **new** destination. The Python 3 companion uses only the standard library and the two checkout release tools.

```powershell
cargo build --release --locked --bins --manifest-path atk-cad/Cargo.toml
cargo build --release --locked --bins --manifest-path atk-mesh/Cargo.toml
python atk-cad/tools/cad_to_mesh.py --project C:/design --session rig --workspace C:/design/.mesh/rig-01
./atk-mesh/target/release/atk-mesh.exe --workspace C:/design/.mesh/rig-01 --port 0
```

The CAD command `{"command":"mesh_snapshot"}` is read-only and available through CLI and MCP. It resolves the current CAD preview tessellation for a part, solid or assembly. Vertices already include the saved pose, per-placement overrides and ancestor transforms. The companion converts CAD world millimetres, Z up, to right-handed Mesh metres, Y up, using `[x,z,-y]/1000`. It writes one `cad.obj`, starts a temporary private Mesh editor, imports the geometry through `import_obj`, and assigns each leaf its full placement path prefixed with `CAD ` and a pivot at the transformed source origin. Each occurrence is separately editable, including repeated sources.

Keep `cad-source.json` beside the native `project.json`. It records CAD session, revision, placement IDs, source transforms, top-level joint/pose metadata where present, Mesh object IDs at import, optional `set_part_spec` material and mounting datums in source coordinates, plus transformed `anchors_world` with origins in metres. Direction vectors receive rotation and axis conversion only. The CAD revision identifies geometry dependencies and should not be used to detect changes to specifications. A missing spec is null. Materials are manufacturing labels only. Choose visual finishes in Mesh.

The conversion freezes geometry once. Parameters, constraints, drawing checks and joints remain in CAD. Reconvert to a new destination after CAD changes. Preview triangles can have separate shells or split edges, especially on profiles with holes. Validate topology before further solid operations. A failed import may leave a partial workspace without the completion sidecar. Existing directories are refused. The companion rejects skipped triangles, missing placements and unexpected merged objects. Keep the source stable during conversion.

Run the cross-tool check on Windows with `python tools/atk_run.py run -- python atk-cad/tests/mesh_handoff.py`. It creates and reopens a solid and a two-placement assembly and checks dimensions, a rotated axis, pivots, names, material and overwrite refusal.
