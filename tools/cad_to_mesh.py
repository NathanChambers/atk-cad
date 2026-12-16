"""Freeze CAD's saved pose into a fresh, editable atk-mesh workspace."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]


def binary(tool, cli=False):
    name = "atk-" + tool
    suffix = ("-cli" if cli else "") + (".exe" if os.name == "nt" else "")
    return ROOT / name / "target" / "release" / (name + suffix)


def request(args, **command):
    p = subprocess.run(args, input=json.dumps(command).encode(), capture_output=True, timeout=180)
    if not p.stdout:
        raise RuntimeError(p.stderr.decode(errors="replace"))
    reply = json.loads(p.stdout)
    if p.returncode or not reply.get("ok"):
        raise RuntimeError(f"{command['command']}: {reply.get('error', reply)}")
    return reply["result"]


@contextmanager
def editor(path):
    # Only manage the child we created. Never attach to a user's open editor.
    with subprocess.Popen([binary("mesh"), "--workspace", path, "--port", "0"],
                          stdout=subprocess.PIPE, text=True) as process:
        try:
            line = process.stdout.readline().strip()
            port = int(line.rsplit(":", 1)[-1])
            yield lambda **cmd: request([binary("mesh", True), "--port", str(port)], **cmd)
        finally:
            if process.poll() is None:
                process.terminate()


def query(send, kind, **scope):
    offset = 0
    while offset is not None:
        result = send(command="query_mesh", kind=kind, offset=offset, **scope)
        yield from result["items"]
        offset = result["next_offset"]


def orientation(xyz):
    x, y, z = xyz
    return [x, z, -y]


def metres(xyz):
    return [v / 1000 for v in orientation(xyz)]


def place_anchors(part):
    transform = part["transform"]
    origin = transform["translation_mm"]
    axes = transform["axes"]

    def rotate(vector):
        return [sum(v * axis[j] for v, axis in zip(vector, axes)) for j in range(3)]

    result = {}
    for key, datum in (part["spec"] or {}).get("mounting_datums", {}).items():
        local = rotate(datum["origin_mm"])
        record = dict(kind=datum["kind"], origin_m=metres([a+b for a,b in zip(origin, local)]))
        for attr in ("direction", "normal"):
            if attr in datum:
                record[attr] = orientation(rotate(datum[attr]))
        result[key] = record
    return result


def write_obj(path, parts):
    base = 1
    with path.open("x", encoding="utf-8") as out:
        for index, part in enumerate(parts):
            mesh = part.pop("mesh")
            # Use a deterministic safe token in OBJ, then assign the full CAD
            # path through Mesh without relying on OBJ whitespace conventions.
            part["token"] = f"placement_{index:05d}"
            print("o", part["token"], file=out)
            for point in mesh["vertices"]:
                print("v", *metres(point), file=out)
            for face in mesh["triangles"]:
                print("f", *(v+base for v in face), file=out)
            base += len(mesh["vertices"])
            part["pivot_m"] = metres(part["transform"]["translation_mm"])
            part["anchors_world"] = place_anchors(part)
            part["triangles"] = len(mesh["triangles"])


def convert(project, session, dest):
    if dest.exists():
        raise FileExistsError(f"Choose a new workspace: {dest}")
    snapshot = request([binary("cad", True), "--project", project, "--session", session],
                       command="mesh_snapshot")
    if (snapshot["schema_version"], snapshot["units"], snapshot["vertices_frame"]) != (1, "mm", "world"):
        raise ValueError("Unexpected CAD coordinate contract")
    parts = snapshot["parts"]
    dest.mkdir(parents=True)
    write_obj(dest / "cad.obj", parts)
    with editor(dest) as send:
        op = send(command="import_obj", path="cad.obj", revision=0)["operation"]
        if op["skipped_invalid_faces"] or op["faces"] != sum(p["triangles"] for p in parts):
            raise ValueError(f"Mesh rejected CAD triangles: {op}")
        objects = {obj["name"]: obj["id"] for obj in query(send, "objects")}
        if set(objects) != {p["token"] for p in parts}:
            raise ValueError("Mesh placement count or names differ from CAD")
        for part in parts:
            obj = objects[part["token"]]
            part["object"] = obj
            send(command="object_rename", object=obj, name="CAD " + part["id"])
            send(command="object_set_origin", object=obj, origin=part["pivot_m"])
        snapshot["mesh_frame"] = "metres, right-handed Y-up: CAD (X,Z,-Y) / 1000"
        snapshot["warnings"].extend(op.get("warnings", []))
        (dest / "cad-source.json").write_text(json.dumps(snapshot, indent=2), encoding="utf-8")
    return snapshot


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--project", type=Path, required=True)
    parser.add_argument("--session", required=True)
    parser.add_argument("--workspace", type=Path, required=True)
    args = parser.parse_args()
    report = convert(args.project.resolve(), args.session, args.workspace.resolve())
    print(json.dumps(dict(project=str(args.workspace / "project.json"),
                          placements=len(report["parts"]), warnings=report["warnings"])))
