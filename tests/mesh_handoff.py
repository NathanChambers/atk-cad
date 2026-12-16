"""Run from toolkit root: python tools/atk_run.py run -- python atk-cad/tests/mesh_handoff.py"""
import json
import os
import subprocess
from pathlib import Path
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from cad_to_mesh import binary, request, convert, query, editor

root = Path(os.environ["ATK_RUN_PROJECT"])


def cad(session, **kwargs):
    return request([binary("cad", True), "--project", root, "--session", session], **kwargs)


cad("shoe", command="set_solid", solid=dict(name="Shoe", operations=[],
    base=dict(shape="box", min_mm=[0,0,0], max_mm=[200,100,50])))
cad("shoe", command="set_part_spec", spec=dict(material="Aluminium", mounting_datums={
    "pin":dict(kind="axis", origin_mm=[40,10,0], direction=[1,0,0])}))
cad("rig", command="set_assembly", assembly=dict(name="Fixture",items=[
    dict(id="fixed",session="shoe"),
    dict(id="turned",session="shoe",rotation_deg=[0,0,90],translation_mm=[500,200,100])]))
for session in ("shoe", "rig"):
    path = root / ".mesh" / session
    command = [sys.executable, Path(__file__).resolve().parents[1] / "tools" / "cad_to_mesh.py",
               "--project", root, "--session", session, "--workspace", path]
    result = json.loads(subprocess.check_output(command))
    report = json.loads((path / "cad-source.json").read_text(encoding="utf-8"))
    assert result["placements"] == len(report["parts"])
    assert report["warnings"] and (path / "project.json").is_file()
    assert len(report["parts"]) == (1 if session == "shoe" else 2)
    with editor(path) as send:
        objects = {o["id"]:o for o in query(send,"objects")}
        for part in report["parts"]:
            obj = objects[part["object"]]
            assert obj["name"] == "CAD " + part["id"]
            assert part["spec"]["material"] == "Aluminium"
            pts = [r["position"] for r in query(send,"vertices",object=obj["id"])]
            bounds = [[round(op(axis),6) for axis in zip(*pts)] for op in (min,max)]
            print(session, obj["name"], obj["origin"], bounds, flush=True)
            if part["id"] == "turned":
                assert obj["origin"] == [.5,.1,-.2]
                assert bounds == [[.4,.1,-.4],[.5,.15,-.2]]
                assert part["anchors_world"]["pin"]["origin_m"] == [.49,.1,-.24]
                assert part["anchors_world"]["pin"]["direction"] == [0,0,-1]
            else:
                assert bounds == [[0,0,-.1],[.2,.05,0]]
        # Exercise a real downstream edit without affecting the CAD source.
        send(command="object_rename", object=obj["id"], name="Independent copy")
        assert "Independent copy" in {o["name"] for o in query(send, "objects")}
    assert cad(session, command="mesh_snapshot")["revision"] == report["revision"]
    try:
        convert(root,session,path)
        raise AssertionError("overwrote destination")
    except FileExistsError:
        pass
