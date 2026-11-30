---
name: atk-cad
description: Use atk-cad to create, inspect, and export dimensioned parts, engineering drawings, and assemblies. Apply when the user asks to work with atk-cad models, join checks, STEP, STL, or the CAD viewer.
---

# atk-cad

- Target an existing project directory and a named session with `atk-cad-cli --project DIR --session ID`. Use an attached MCP server when it targets the requested project and session.
- When configuring stdio MCP, launch `atk-cad-cli --project DIR --session ID --mcp`. Use a separate process for each session.
- Use `list_sessions` to find saved models and `inspect` to read a model before editing. Use `--commands` or `help` to discover schemas. Pass a command name as `help.topic` for one schema.
- Send native JSON through stdin, `--file FILE`, or `--command JSON`. In MCP, call the tool by name and omit the outer `command` field.
- Batch known steps as a CLI JSON array or a `batch` command with a `commands` array. Split a batch when a later input depends on a returned value. After an execution error, use `failed_command` and `replies` to see where to resume. Earlier successful writes stay applied.
- Use a flat batch of named commands. A malformed list fails before execution.
- Use `set_part` for a dimensioned extruded profile. Use `set_solid` for construction from box and cylinder operations. Both commands replace the session model. Keep separately editable parts in their own sessions and compose them with `set_assembly`.
- Use millimetres. Use `list_elements`, `inspect_element`, and `measure_elements` to query profile-based parts. Use `check_interference` to check fitted parts modeled in a shared datum.
- For fastener joins, look up the size with `inspect_fastener`. Use `check_fastener_join` on the two cylindrical subtraction operations in their source sessions. Treat its result as a CAD geometry check.
- Export STEP from the source part session. Use `export_drawing` for profile-based engineering sheets and `export_stl` for constructed print parts. Pass `output_path` in the export command or `--output FILE` for a single CLI export. Relative output paths resolve from the project directory. Verify the output paths in the replies.
- When the user wants the viewer, run `atk-cad --project DIR --session ID` and share the printed URL. Use the workspace picker to switch sessions.
- When diagnosing a workflow, add `--debug` to record native requests and replies. Use `--replay FILE` to read those events.
