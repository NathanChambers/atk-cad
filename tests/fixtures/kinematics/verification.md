# External kinematics verification

The independent check used the checkout-built release CLI at `%TEMP%/atk-cad-kinematics-release/release/atk-cad-cli.exe`, version `0.1.0`. The [hinge example](hinge_sweep.py) and the [FSAE reproduction instructions](README.md) describe how to generate the cases.

Independent processes returned identical CLI and MCP results for `analysis_snapshot`, `list_kinematics`, and `inspect_kinematics` across all five saved runs. The hinge had one current and one stale run, each with seven solved samples and one failed stop sample. Bump, heave, and roll were current against the same FSAE source, with nine solved samples each. All sampled placement IDs resolved in the matching assembly. Heave and roll exposed bilateral suspension metrics, roll-center conditioning, and CG and front-axle overlays.

On a disposable copy of the hinge project, the CLI registered a fresh ID and MCP repeated the identical request successfully. Both entry points rejected an unknown placement with the same error, and `list_kinematics` showed no published record for that request.

Playwright review of the checkout release viewer exercised named poses, chart seeking, playback, table selection, failed samples, overlays and stale history. Editing a hinge placement while the run was open disabled playback and preserved the range and diagnostics. Registering a new run left both revisions available. Playback and scrubbing left the saved assembly SHA-256 unchanged. At a 390 px viewport, the canvas ends above the docked panel without horizontal overflow. On the FSAE fixture, all three runs showed nine rows and visible geometry overlays, and selecting the full-roll row updated the chart and roll-center reading.

Run `cargo test --release --locked --manifest-path atk-cad/Cargo.toml --test kinematics_workflow` from the toolkit root for the source preservation, persistence, and stale-run regression.
