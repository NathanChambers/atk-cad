"""Build a disposable hinge project and publish an external kinematics sweep."""

import argparse
import json
import math
from pathlib import Path
import subprocess


def run(cli, project, request):
    command = [str(cli), "--project", str(project), "--session", "hinge-review"]
    result = subprocess.run(
        command, input=json.dumps(request), capture_output=True, text=True, encoding="utf-8", check=False
    )
    if result.returncode != 0:
        raise RuntimeError(result.stdout or result.stderr)
    reply = json.loads(result.stdout)
    if not reply["ok"]:
        raise RuntimeError(reply["error"])
    return reply.get("result")


def box(session, label, minimum, maximum):
    return {
        "session": session,
        "request": {
            "command": "set_solid",
            "solid": {
                "name": label,
                "base": {"shape": "box", "min_mm": minimum, "max_mm": maximum},
                "operations": [],
            },
        },
    }


def setup(cli, project):
    run(cli, project, {
        "command": "project_batch",
        "commands": [
            box("hinge-base", "Base", [-14, -15, -5], [54, 15, 0]),
            box("hinge-lid", "Lid", [0, -12, 0], [48, 12, 3]),
            {
                "session": "hinge-review",
                "request": {
                    "command": "set_assembly",
                    "assembly": {
                        "name": "External hinge sweep",
                        "items": [
                            {"id": "base", "session": "hinge-base"},
                            {"id": "lid", "session": "hinge-lid", "translation_mm": [0, 0, 2]},
                        ],
                    },
                },
            },
        ],
    })


def sweep(snapshot):
    lid = next(item for item in snapshot["placements"] if item["id"] == "lid")
    pivot = lid["transform"]["translation_mm"]
    samples = []
    for degrees in (0, 15, 30, 45, 60, 75, 90, 105):
        if degrees > 90:
            samples.append({"value": degrees, "label": "Beyond stop", "status": "failed",
                            "diagnostic": "Requested opening exceeds the 90° hinge stop."})
            continue
        radians = math.radians(degrees)
        cosine = math.cos(radians)
        sine = math.sin(radians)
        sample = {
            "value": degrees,
            "status": "solved",
            "placements": {
                "lid": {"axes": [[cosine, 0, sine], [0, 1, 0], [-sine, 0, cosine]], "translation_mm": pivot},
            },
            "metrics": {"tip-rise": 48 * sine},
            "overlays": {"pivot": {"origin_mm": pivot, "direction": [0, 1, 0]}},
        }
        labels = {0: "Closed", 45: "Half open", 90: "Fully open"}
        if degrees in labels:
            sample["label"] = labels[degrees]
        samples.append(sample)
    return {
        "schema_version": 1,
        "source": {"session": snapshot["session"], "revision": snapshot["revision"],
                   "snapshot_schema_version": snapshot["schema_version"]},
        "solver": {"name": "Analytic hinge sweep", "version": "1.0"},
        "case": {"id": "hinge-opening", "label": "Hinge opening"},
        "geometry": {"frame": "assembly", "length_unit": "mm"},
        "sweep": {"label": "Opening", "unit": "deg"},
        "metrics": {"tip-rise": {"label": "Tip rise", "unit": "mm"}},
        "overlays": {"pivot": {"label": "Hinge axis", "kind": "axis"}},
        "samples": samples,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--project", type=Path, required=True, help="New disposable project directory")
    parser.add_argument("--id", default="hinge-test")
    args = parser.parse_args()
    args.project.mkdir(parents=True, exist_ok=False)
    cli = args.cli.resolve()
    setup(cli, args.project)
    snapshot = run(cli, args.project, {"command": "analysis_snapshot"})
    bundle = sweep(snapshot)
    run(cli, args.project, {"command": "register_kinematics", "id": args.id, "bundle": bundle})
    print(args.project)


if __name__ == "__main__":
    main()
