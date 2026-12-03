# atk-cad

Build dimensioned solid parts with an agent. Export a STEP solid for CAD exchange and a dimensioned engineering sheet for review or printing.

## Build

From the toolkit root:

```powershell
cargo build --release --locked --bins --manifest-path atk-cad/Cargo.toml
```

Install `atk-cad` and `atk-cad-cli` on your PATH with `cargo install --path atk-cad --locked`.

Copy the [atk-cad skill](.agents/skills/atk-cad/SKILL.md) into an `atk-cad` folder in your agent's skills directory. For a Codex project, use `.agents/skills/atk-cad/SKILL.md` under the project root.

## Create and export a part

Run the checkout-built CLI from the toolkit root. Replace `.` with an existing project directory to save the part elsewhere.

```powershell
$cad = Resolve-Path ./atk-cad/target/release/atk-cad-cli.exe
& $cad --project . --session bracket --file ./atk-cad/tests/fixtures/stepped-bracket.json
'{"command":"inspect"}' | & $cad --project . --session bracket
'{"command":"export_step"}' | & $cad --project . --session bracket
'{"command":"export_drawing"}' | & $cad --project . --session bracket
```

Open `.cad/session-bracket/drawing.svg` in a browser or vector editor. Print on A4 landscape at 100% to preserve the scale shown on the sheet. Open `.cad/session-bracket/part.step` in your CAD application.

The session stores its editable source in `part.json`. Submit a new `set_part` command to replace that source, then rerun the exports to refresh the files. Different session names let you work on different parts within a project.

## Open the viewer

From the toolkit root, start the checkout-built viewer and open the localhost URL it prints.

```powershell
./atk-cad/target/release/atk-cad.exe --project . --session bracket
```

Use the folder button or Ctrl+P to open the project browser. Browse folders, search by model name or session ID, and narrow results by asset type. Switch between CAD thumbnails and a compact list. Use the arrow keys and Enter to open a search result. Select a placement under **Used in** to open its assembly and center the placement in the viewport.

Select a model and use **Move to folder** to organize it. Enter a path such as `Parts/Fasteners` to create the folder as part of the move. Clear the path to move the model to **Unfiled**. Parent folders include their descendants. Folder assignments leave the session ID and assembly placements intact.

Use **Move to Trash** on a workspace to take it out of the active library. Active assembly references block the move. To recover a workspace, open **Trash**, select it, and click **Restore workspace**. Restore dependencies first when recovering a subassembly or assembly. Trashing retains the model, folder assignment, and any exports stored in the session directory.

Drag the 3D view to orbit, right-drag or Shift-drag to pan, and scroll to zoom. When the viewport has keyboard focus, use Shift with the arrow keys to pan. Use Fit to recenter the workspace and reset zoom. Choose an orthographic isometric, front, top, or right view from the header, or use Perspective to switch projection while keeping the current angle. Open the engineering drawing with the sheet icon. It shows the current part over the 3D view.

The viewer follows saved model changes. Export STEP and SVG files through the CLI or MCP. The 3D view requires WebGL.

Use `--port PORT` to choose a fixed port. The default is an available localhost port.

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
| `export_drawing` | Optional `output_path` | Writes an SVG with third-angle views and dimensions for the base extrusion. The default filename is `drawing.svg`. |
| `set_solid` | `solid.name`, `solid.base`, `solid.operations` | Saves an editable construction with one closed shell. |
| `boolean_solid` | `op`, `other_session`, optional `id`, optional `padding_mm` | Appends a union, subtraction, or intersection with an embedded snapshot of another constructed solid. |
| `refresh_boolean_operand` | `id`, optional `other_session` | Replaces the operand snapshot of a named Boolean operation with its current source recipe. |
| `pad_solid` | `padding_mm` | Applies a uniform outward offset to the current constructed solid and preserves its recipe inside the new base. |
| `list_parameters` | | Lists project parameter definitions and their resolved values. |
| `set_parameters` | `parameters` | Adds or updates shared project parameters and validates the dependent solids before saving. |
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
| `help` | Optional `topic` | Lists command schemas or returns the schema for one command. |
| `batch` | `commands` | Runs a list of native commands in order in the current session. |
| `project_batch` | `commands` of `{session, request}` | Runs native commands across sessions of the same project and stops at a failed command or saved check. |

List profile vertices in perimeter order, starting at any vertex and using either winding. Closure is implicit. A profile supports 3 to 24 straight-sided vertices and may be concave. Each vertex must form a corner, and the boundary must be simple. The model extrudes the profile from Z = 0 along +Z. Coordinates are in millimetres with up to three decimal places and magnitudes up to 100,000. The height must be positive. Part names use 1 to 48 printable ASCII characters excluding backslashes.

Each entry in `through_holes` has `center_mm: [x, y]` and `diameter_mm`. Through holes must fit inside the base without touching one another or the outer profile. The solid and STEP export approximate each hole using 32 straight segments. The engineering sheet shows the nominal holes as circles.

Each entry in `components` has a `name`, `min_mm: [x, y, z]`, and `max_mm: [x, y, z]`. These axis-aligned boxes share the base datum and appear as separate bodies in the 3D viewer and STEP export. Use them for component envelopes. The `inspect` command reports the combined XYZ size and solid count.

Extremely thin or nearly coincident features can fall below the tolerances of the receiving CAD application.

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

### Construct a solid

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

Use `parameter_overrides` on a placement of an expression-backed solid to supply numeric values for existing project parameters at that placement. For example, two placements of a tube recipe can share its diameter and wall thickness while setting `{"tube_length_mm":220}` and `{"tube_length_mm":310}`. Dependent expressions are evaluated in each placement. Exporting the source session uses its own recipe and project values, so materialize an individual size in a source session if it needs a standalone manufacturing export.

Edit existing sessions by default. Use `patch_solid` or `patch_assembly` for localized changes, and keep operation and placement IDs stable when replacing a recipe. Use viewer display groups to organize inspection. Use a subassembly when several parts need a shared placement, motion, check, or reuse boundary.

### Move a lid or a slide

Author a joint on a direct assembly item. The axis and origin use assembly coordinates. The item's saved placement is its zero position. Use degrees for a `revolute` joint and millimetres for a `prismatic` joint.

```json
{"command":"set_joint","joint":{"id":"lid_hinge","item":"upper","kind":"revolute","origin_mm":[0,70,27],"axis":[-1,0,0],"limits":[0,105],"step":1}}
```

Run `check_motion` from the saved pose or pass a `pose` object of current joint positions. Other joints stay at that pose during the check. The returned range stops at the last checked clear position before the first sampled collision in each direction. Travel is sampled at the joint's step size. Thin collisions between samples may require a smaller step.

Open **Interact** in a joint-backed assembly. Click a joint's viewport node to activate it. Drag the active joint's handle along its guide or use the slider. Part selection is paused until you leave Interact. The viewer's pose is temporary. Use `set_pose` to save a pose.

### Check selected assembly placements

For a targeted clearance check, pass placement paths on both sides of `scopes`:

```json
{"command":"check_assembly_clearance","scopes":{
  "left":["frame/hoop","frame/bracket"],"right":["suspension","steering","driver"]
}}
```

Use the slash-qualified placement IDs returned by `analysis_snapshot`. A group path selects all its descendant leaves. Both lists must be nonempty. Repeated selections on one side count once, and any leaf selected on both sides is an error. Unknown paths are rejected. The check compares only cross-scope pairs and preserves the unscoped report's pair order and orientation. Supply `pose` as usual to override saved joint positions.

### Preview results from an external solver

Run `{"command":"analysis_snapshot"}` against a saved assembly through the CLI or MCP. It returns schema version `1`, the session and revision, units, parameters, joints, current joint positions, and leaf placements with stable IDs. Placement source sessions can be queried separately for modeled hardpoints and other features. Transforms map source-part coordinates to assembly coordinates. The three `axes` vectors are world directions of the source X, Y and Z axes, and `translation_mm` is the world position of the source origin.

Run `list_features` or `measure_features` with a `placement` ID in the assembly session to query evaluated features in that placement's source coordinates, including its parameter overrides. Use the placement transform from the snapshot to map those coordinates into the assembly.

An external program can write results with the same session and revision. Set `schema_version` to `1` and supply `frames` containing a `label`, an object `placements` keyed by leaf placement ID, and optional numeric `metrics`. Placement transforms use the snapshot's convention and are absolute. Each frame starts from the saved assembly pose. Import the JSON using **External analysis** in the viewer and select a frame to inspect it. Results are temporary and tied to the originating model revision. Physical constraints and the choice of metrics are owned by the external solver.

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
