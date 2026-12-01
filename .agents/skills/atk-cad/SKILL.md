---
name: atk-cad
description: Use atk-cad to create, inspect, and export dimensioned parts, engineering drawings, and assemblies. Apply when the user asks to work with atk-cad models, join checks, STEP, STL, or the CAD viewer.
---

# atk-cad

- Target an existing project directory and a named session with `atk-cad-cli --project DIR --session ID`. Use an attached MCP server when it targets the requested project and session.
- When configuring stdio MCP, launch `atk-cad-cli --project DIR --session ID --mcp`. Use a separate process for each session.
- Use `list_sessions` to find saved models and `inspect` to read a model before editing. Use `--commands` or `help` to discover schemas. Pass a command name as `help.topic` for one schema.
- Send native JSON through stdin, `--file FILE`, or `--command JSON`. In MCP, call the tool by name and omit the outer `command` field.
- Batch commands with known inputs in the same session. Use MCP `batch` with a `commands` array or CLI `--batch --input FILE` with a prepared JSON array. Split the sequence when a later command needs a returned value. After an execution error, use `failed_command` and `replies` to see where to resume. Earlier successful writes stay applied.
- Use a flat batch of named commands. For several sessions, use `project_batch` with `commands` containing `{session,request}` entries. Include `run_checks` before exports to stop if a saved check fails. Invalid lists fail before execution, and earlier successful steps stay applied on an execution failure.
- Use `set_part` for a dimensioned extruded profile. Use `set_solid` for editable boolean constructions from boxes, cylinders, embedded recipes, or padded primitives. Both commands replace the session model. Keep separately editable parts in their own sessions and save the full assembly, including any joints, pose and named checks, with one `set_assembly` command.
- Edit the existing session by default. Inspect its recipe and use `patch_solid` or `patch_assembly` for scoped changes. When replacing a recipe in place, preserve stable operation and placement IDs so measurements, checks and viewer selections still identify the intended geometry. Create a variant session when the user asks for an alternative or comparison.
- Use display groups to organise items for inspection. Create subassemblies for units that move, are checked, or are reused together.
- Use `boolean_solid` to union, subtract, or intersect another constructed session in the shared XYZ datum. Optional `padding_mm` uniformly expands the operand before the operation. Use `pad_solid` for an outward offset of the current solid. Embedded recipes are snapshots and keep their references to shared project parameters. Use `refresh_boolean_operand` with its operation ID to update the snapshot when the source recipe changes.
- Use millimetres. Use `list_elements`, `inspect_element`, and `measure_elements` to query profile-based parts. Use `check_interference` to check fitted parts modeled in a shared datum.
- For fastener joins, look up the size with `inspect_fastener`. Use `check_fastener_join` on the two cylindrical subtraction operations in their source sessions. Treat its result as a CAD geometry check.
- Export STEP from the source part session. Use `export_drawing` for profile-based engineering sheets and `export_stl` for constructed print parts. Pass `output_path` in the export command or `--output FILE` for a single CLI export. Relative output paths resolve from the project directory. Verify the output paths in the replies.
- When the user wants the viewer, run `atk-cad --project DIR --session ID` and share the printed URL. Use the workspace picker to switch sessions.
- When diagnosing a workflow, add `--debug` to record native requests and replies. Use `--replay FILE` to read those events.
