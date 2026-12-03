# External kinematics results

ATK-CAD owns the saved assembly and the registration of external results. A solver reads `analysis_snapshot` and any required part features, then computes and publishes a result through CLI or MCP. The viewer reads registered results and selects a sample for display. Scrubbing changes the displayed pose only. Solver settings, constraints, and the meaning of domain-specific metrics belong to the solver case.

## Version 1 bundle

Each bundle represents one ordered test run. The following example contains one solved sample and one failed attempt.

```json
{
  "schema_version": 1,
  "source": {
    "session": "hinge-review",
    "revision": "14a4d6e0ea78fd08",
    "snapshot_schema_version": 1
  },
  "solver": {"name": "hinge-sweep", "version": "1.0"},
  "case": {"id": "open-hinge", "label": "Open hinge"},
  "geometry": {"frame": "assembly", "length_unit": "mm"},
  "sweep": {"label": "Target opening", "unit": "deg"},
  "metrics": {
    "clearance": {"label": "Minimum clearance", "unit": "mm"}
  },
  "overlays": {
    "pivot": {"label": "Hinge axis", "kind": "axis"}
  },
  "samples": [
    {
      "value": 0,
      "label": "Closed",
      "status": "solved",
      "placements": {
        "hinge/lid": {
          "axes": [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
          "translation_mm": [0, 0, 0]
        }
      },
      "metrics": {"clearance": 2.5},
      "overlays": {
        "pivot": {"origin_mm": [0, 0, 0], "direction": [0, 0, 1]}
      }
    },
    {"value": 15, "status": "failed", "diagnostic": "No solution at this opening"}
  ]
}
```

- The source session, revision and snapshot schema version come from `analysis_snapshot`. The revision is an opaque equality token scoped to the target project and session. Compare it through the same library revision path as the snapshot, including nested dependencies. A view cache stamp is a separate value.
- Solved poses are absolute source-part-to-assembly transforms, using the snapshot's convention. Rows of `axes` are directions of the source X, Y and Z axes in assembly coordinates. Use slash-qualified leaf IDs from `placements`. An omitted placement uses its saved transform from the matching revision, independently for every sample. Represent a telescoping component as independently moving rigid leaves, such as a damper body and rod. Report their separation as a metric. Version 1 samples carry transforms and preserve the source shapes and parameters.
- Sample order defines playback. `value` records the solver's sweep input and may increase, decrease, or repeat. The optional label marks a named pose. Charts and tables keep the sample index so repeated sweep values select the correct frame.
- Metric definitions give every series a label and unit. A solved sample can omit a metric or report it as `null` when unavailable, for example at a singular measurement. Preserve the gap in plots and omit unavailable values from aggregates. `1` denotes a dimensionless metric. The viewer displays the reported units without conversion.
- Overlay definitions identify point or axis series. A point sample has `position_mm`. An axis sample has `origin_mm` and a unit `direction`. Coordinates are in the assembly frame. Omitted overlays are hidden for that sample. Solvers can use these primitives for construction geometry, geometric roll center, CG or reference axes.
- Failed samples preserve the sweep value and a diagnostic. They carry no placements, metrics or overlays. Playback stops or skips a failed sample with a visible indication. Interpolation, if offered, stays between adjacent solved samples and affects only the displayed pose. Physical readings and checks always use solved samples.
- Optional case `notes` and `assumptions` record provenance. Each assumption has a label, a finite value and a unit. These values let a vehicle case record mass, wheelbase and CG assumptions without assigning vehicle-specific meaning to the CAD format.

## Registration and reopen

CLI and MCP use the same registration validator and storage path. The caller supplies an ID scoped to the assembly session. Validate a complete bundle before making it visible. Committing a result is atomic. Retrying an identical normalized bundle under the same ID succeeds without writing a duplicate. Reject reuse of an ID for different content. A failed validation or interrupted write leaves previously published runs intact.

New registrations require a current source snapshot. Recheck the revision after validation and before publication. A source edit after publication makes the run stale. Reject wrong sessions, unsupported versions, malformed fields, unknown placement IDs, mixed coordinate frames or geometry units, non-finite numbers, undeclared metric and overlay keys, invalid axes and oversized input. Producers must use unique JSON object keys. Rigid axes must be orthonormal and right-handed within `1e-6`. Direction vectors must have length one within the same tolerance.

Initial limits are 8 MiB of UTF-8 JSON and 2,000 samples per run, with up to 64 metric and 64 overlay definitions. Require 1–64 ASCII letters, digits, hyphens or underscores for run and series IDs. Limit labels to 128 UTF-8 bytes and diagnostic or notes text to 2,048 bytes. Overlay values, transforms and metric values are data only. No executable commands, URLs or file paths are read from the result.

Persist each result as a separate session-owned record, outside the assembly and parameters. A fresh process can list and inspect it. Classify it using the live snapshot. A run is **current** when its revision matches, **stale** when it changed, and **source unavailable** when the CAD source cannot be resolved. A run remains inspectable in all three states. Stale or unavailable runs show their saved metrics, diagnostics and provenance, with geometry playback disabled. If the viewer receives a new source revision during playback, drop the display override, clear the overlays, and return to the saved CAD pose. Import a new run with a new ID for the revised assembly.

The first version stores results rather than historical CAD meshes. Opening old CAD projects requires no migration. Existing assembly files, snapshot v1, native joint checks, and the local motion endpoint retain their behavior. The older illustrative external frame format in the README is a separate shape and has no registration path. A producer can adapt it by adding provenance, a sweep, explicit statuses, and declared series.

## Acceptance for implementation

Use an external hinge sweep to prove the schema, CLI/MCP round-trip, and viewer playback independently of vehicle semantics. Check that opening or scrubbing a run preserves the saved CAD pose, a failed sample shows a gap, and a reopened process returns the same run. Edit a nested CAD dependency and confirm that stale results retain their data and disable playback. Reimport against the new snapshot and confirm that both runs remain inspectable. Include malformed and interrupted registration cases. Follow with an FSAE sweep using the same result contract for toe, camber, damper travel and geometric roll-center overlays.
