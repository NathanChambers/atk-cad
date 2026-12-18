# CAD workflow

Use `list_sessions` to find an unknown model. Read its recipe with `inspect`. Dimensions use millimetres. Preserve named parameters and mating geometry, then check affected dimensions and fits. Use `help` with a command name as the topic to read its schema.

## Model and revise

- Use `set_part` for a dimensioned extruded profile. Use `set_solid` for editable boolean constructions from boxes, cylinders, embedded recipes, or padded primitives. Both commands replace the session model. Keep separately editable parts in their own sessions and save the full assembly, including any joints, pose and named checks, with one `set_assembly` command.
- Edit the existing session by default. Inspect its recipe and use `patch_solid` or `patch_assembly` for scoped changes. When replacing a recipe in place, preserve stable operation and placement IDs so measurements, checks and viewer selections still identify the intended geometry. Create a variant session when the user asks for an alternative or comparison.
- Use named project nodes when recipes only need to share geometry points in the project frame. Move these points with `set_nodes`. Use named parameters for editable dimensions such as reach, rise, and stock size, and update their shared values with `set_parameters`.
- For parts with the same construction, author one expression-backed solid and place it repeatedly with distinct placement IDs. Use `parameter_overrides` for numeric differences such as upper and lower arm reach. Adjust an existing placement with `patch_assembly`. Model an extra bracket as its own part when it is manufactured separately. Use a dedicated source recipe when the construction differs.
- Use display groups to organise items for inspection. Create subassemblies for units that move, are checked, or are reused together.
- Use `boolean_solid` to union, subtract, or intersect another constructed session in the shared XYZ datum. Optional `padding_mm` uniformly expands the operand before the operation. Use `pad_solid` for an outward offset of the current solid. Embedded recipes are snapshots and keep their references to shared project parameters. Use `refresh_boolean_operand` with its operation ID to update the snapshot when the source recipe changes.

## Verify the assembly

- For a component that must follow mating geometry, model both mounting features and use their locations as named points with `set_datums`. Reference the same project nodes in the mating recipes and point definitions when the pickups are shared in the project frame. Define an axis between the points with a roll reference. Bind the parent-local frame with `datum_axis` in `set_assembly` or `patch_assembly`, and use `datum_parameters` for source dimensions that must follow named axis lengths. Keep fixed stock sizes independent of those lengths.
- After moving a pickup, use `list_datums` to inspect exact points and axis lengths and `analysis_snapshot` to inspect the saved assembly's resolved placements and bindings. Check fit separately at each end by comparing the modeled mating features in the same assembly frame, including the required center or axis alignment and seating. Use `list_features` or `measure_features` to inspect supported features in placement source coordinates and the snapshot transforms to compare across placements. Run `check_assembly_clearance` for unintended overlap on the same saved assembly. A clear interference report can also occur when a part is floating free of its mounts.
- Use millimetres. Use `list_elements`, `inspect_element`, and `measure_elements` to query profile-based parts. Use `check_interference` to check fitted parts modeled in a shared datum.
- For fastener joins, look up the size with `inspect_fastener`. Use `check_fastener_join` on the two cylindrical subtraction operations in their source sessions. Treat its result as a CAD geometry check.

## Run and recover work

- Use a flat batch of named commands. For several sessions, use `project_batch` with `commands` containing `{session,request}` entries. Include `run_checks` before exports to stop if a saved check fails. Invalid lists fail before execution, and earlier successful steps stay applied on an execution failure.
- For work that may outlast the CLI or MCP client, submit `batch_submit` with a stable `id` and native `commands`. Poll `batch_status` in the same project and session, with `reply` set to the one-based command index to retrieve a receipt. If acknowledgement is lost, reuse the same ID and commands. If the editor exits mid-job, inspect the saved part and receipts before issuing replacement edits. Use `editor_lease` to pin, renew, or close the job editor once idle.
- When diagnosing a workflow, add `--debug` to record native requests and replies. Use `--replay FILE` to read those events.

## Export and review

- Export STEP from the source part session. Use `export_drawing` for profile-based engineering sheets and `export_stl` for constructed print parts. Pass `output_path` in the export command or `--output FILE` for a single CLI export. Relative output paths resolve from the project directory. Verify the output paths in the replies.
- When the user wants the viewer, run `atk-cad --project DIR --session ID` and share the printed URL. Use the workspace picker to switch sessions.
- For an editable static handoff to atk-mesh, inspect `mesh_snapshot` (world-space millimetres, already posed). With both release builds present, run `python atk-cad/tools/cad_to_mesh.py --project DIR --session ID --workspace NEW_DIR` from the toolkit root. Keep `cad-source.json` for part identity, material and mounting datums. Mesh receives Y-up metres and separate objects. Constraints and parametric edits stay in CAD.
