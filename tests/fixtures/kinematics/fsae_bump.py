"""Solve prescribed vertical travel for an illustrative FSAE rear suspension."""

import argparse
import json
import math
import subprocess
from pathlib import Path


SESSION = "fsae-rear"
CLEARANCE_SESSION = "fsae-clearance"
IDENTITY = ((1, 0, 0), (0, 1, 0), (0, 0, 1))
HARDPOINTS = {
    "upper-front": (110, 245, 318),
    "upper-aft": (-110, 245, 318),
    "upper-ball": (0, 501, 320),
    "lower-front": (110, 245, 145),
    "lower-aft": (-110, 245, 145),
    "lower-ball": (0, 501, 145),
    "toe-inner": (-110, 245, 213.21),
    "toe-outer": (-42, 501, 214),
    "damper-top": (-45, 275, 365),
    "damper-bottom": (-39.102, 410, 175),
    "wheel": (0, 600, 230),
}
CONSTRAINTS = (
    ("upper-front", "upper-ball"),
    ("upper-aft", "upper-ball"),
    ("lower-front", "lower-ball"),
    ("lower-aft", "lower-ball"),
    ("toe-inner", "toe-outer"),
)
METRICS = {
    "toe": ("Toe-in", "deg"),
    "camber": ("Positive camber", "deg"),
    "damper_length": ("Damper eye separation", "mm"),
    "damper_compression": ("Damper compression from nominal", "mm"),
    "upper_mount_error": ("Upper damper eye fit error", "mm"),
    "lower_mount_error": ("Lower damper eye fit error", "mm"),
    "constraint_error": ("Maximum constraint residual", "mm"),
    "collision_volume": ("Damper scope intersection volume", "mm³"),
}
REGIMES = {
    "bump": ("fsae-left-bump", "FSAE left wheel bump and droop", "Left wheel vertical travel"),
    "heave": ("fsae-rear-heave", "FSAE rear heave", "Equal vertical travel per wheel"),
    "roll": ("fsae-rear-roll", "FSAE rear roll", "Left vertical travel, right opposite"),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cad", required=True, type=Path)
    parser.add_argument("--project", required=True, type=Path, help="New fixture project directory")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--regime", choices=(*REGIMES, "all"), default="bump")
    parser.add_argument("--mass", type=float, default=280)
    parser.add_argument("--wheelbase", type=float, default=1550)
    parser.add_argument("--cg-forward", type=float, default=700)
    parser.add_argument("--cg-height", type=float, default=300)
    parser.add_argument("--toe-inner-height", type=float, default=HARDPOINTS["toe-inner"][2])
    parser.add_argument("--upper-inner-height", type=float, default=HARDPOINTS["upper-front"][2])
    args = parser.parse_args()

    assumptions = [
        {"label": label, "value": value, "unit": unit}
        for label, value, unit in (
            ("Vehicle mass with driver", args.mass, "kg"),
            ("Wheelbase", args.wheelbase, "mm"),
            ("CG ahead of rear axle", args.cg_forward, "mm"),
            ("CG lateral offset", 0, "mm"),
            ("CG above ground", args.cg_height, "mm"),
        )
    ]
    if not all(math.isfinite(item["value"]) for item in assumptions):
        parser.error("Scenario assumptions must be finite")
    if not all(map(math.isfinite, (args.toe_inner_height, args.upper_inner_height))):
        parser.error("The inboard pickup heights must be finite")
    if args.project.exists() and any(args.project.iterdir()):
        parser.error("Use an empty directory for this standalone fixture")

    args.project.mkdir(parents=True, exist_ok=True)
    cad = args.cad.resolve()
    build_fixture(cad, args.project, args.toe_inner_height, args.upper_inner_height)
    snapshot = run_cad(cad, args.project, SESSION, {"command": "analysis_snapshot"})
    hardpoints = {side: {name: snapshot_point(snapshot, side, name) for name in HARDPOINTS} for side in ("left", "right")}
    sessions = {item["id"]: item["session"] for item in snapshot["placements"]}
    regimes = REGIMES if args.regime == "all" else (args.regime,)
    bundles = {}
    for regime in regimes:
        bundles[regime] = make_bundle(cad, args, snapshot, hardpoints, sessions, assumptions, regime)

    current = run_cad(cad, args.project, SESSION, {"command": "analysis_snapshot"})
    if snapshot["revision"] != current["revision"]:
        raise RuntimeError("Source assembly changed during the sweep")

    for regime, bundle in bundles.items():
        output = args.output
        if args.regime == "all" and regime != "bump":
            output = output.with_stem(f"{output.stem}-{regime}")

        output.write_text(json.dumps(bundle, indent=2, allow_nan=False) + "\n", encoding="utf-8")
        samples = bundle["samples"]
        print(f"{regime}: {sum(sample['status'] == 'solved' for sample in samples)}/{len(samples)} samples solved")
        print(output.resolve())


def make_bundle(cad, args, snapshot, hardpoints, sessions, assumptions, regime):
    bilateral = regime != "bump"
    case_id, label, sweep = REGIMES[regime]
    note = "Positive toe is toe-in and positive camber tilts the top of each wheel outward. "
    note += "Positive damper travel is compression. Clearance checks the damper against nearby upper arms, tyre and frame rails. "
    note += "This is prescribed geometry in the rear assembly frame, without force balance or compliance. "
    if bilateral:
        note += "Rear roll-center position uses projected arm lines and geometric tyre contact. CG and front axle are references only."
        note += " Low crossing sine means the reported roll center is sensitive and can move outside the track."
        definitions = {
            f"{side}_{key}": (f"{side.title()} {metric.lower()}", unit)
            for side in ("left", "right") for key, (metric, unit) in METRICS.items()
        }
        definitions.update({
            "roll_center_height": ("Rear roll center Z (chassis)", "mm"),
            "roll_center_lateral": ("Rear roll center Y (chassis)", "mm"),
            "roll_center_defined": ("Rear roll center defined", "1"),
            "roll_center_crossing_sine": ("Smallest roll-center crossing sine", "1"),
        })
        overlays = {
            f"{side}_{key}": {"label": f"{side.title()} {overlay}", "kind": kind}
            for side in ("left", "right")
            for key, overlay, kind in (("wheel_centre", "wheel centre", "point"), ("damper_axis", "damper axis", "axis"))
        }
        overlays["roll_center"] = {"label": "Rear geometric roll center", "kind": "point"}
    else:
        note += "The right corner stays at nominal."
        definitions = METRICS
        overlays = {
            "wheel_centre": {"label": "Left wheel centre", "kind": "point"},
            "damper_axis": {"label": "Damper axis", "kind": "axis"},
        }

    overlays["cg"] = {"label": "Assumed vehicle CG", "kind": "point"}
    overlays["front_axle"] = {"label": "Assumed front axle", "kind": "axis"}
    if regime == "roll":
        note += " Playback levels the rear tyre contacts on a common ground plane. Toe and camber readings are chassis-relative."
        definitions["body_roll"] = ("Chassis roll", "deg")
        overlays.update({
            "left_contact": {"label": "Left tyre contact", "kind": "point"},
            "right_contact": {"label": "Right tyre contact", "kind": "point"},
        })
    samples = []
    for travel in range(-40, 41, 10):
        sample = make_sample(cad, args.project, hardpoints, sessions, regime, travel)
        if sample["status"] == "solved":
            sample["overlays"]["cg"] = {"position_mm": (args.cg_forward, 0, args.cg_height)}
            wheel_height = hardpoints["left"]["wheel"][2]
            sample["overlays"]["front_axle"] = {"origin_mm": (args.wheelbase, 0, wheel_height), "direction": (0, 1, 0)}
            if regime == "roll":
                ground_roll_sample(sample, snapshot["placements"], hardpoints)

        samples.append(sample)

    return {
        "schema_version": 1,
        "source": {
            "session": SESSION,
            "revision": snapshot["revision"],
            "snapshot_schema_version": snapshot["schema_version"],
        },
        "solver": {"name": "FSAE rigid rear suspension", "version": "1.1"},
        "case": {
            "id": case_id,
            "label": label,
            "notes": note,
            "assumptions": assumptions,
        },
        "geometry": {"frame": "assembly", "length_unit": "mm"},
        "sweep": {"label": sweep, "unit": "mm"},
        "metrics": {key: {"label": name, "unit": unit} for key, (name, unit) in definitions.items()},
        "overlays": overlays,
        "samples": samples,
    }


def build_fixture(cad, project, toe_inner_height, upper_inner_height):
    nodes = {}
    parts = []
    hardpoints = dict(HARDPOINTS)
    for key, height in (("toe-inner", toe_inner_height), ("upper-front", upper_inner_height), ("upper-aft", upper_inner_height)):
        hardpoints[key] = (*hardpoints[key][:2], height)
    for side, sign in (("left", 1), ("right", -1)):
        points = {key: (x, y * sign, z) for key, (x, y, z) in hardpoints.items()}
        nodes.update({f"{side}-{key}": point for key, point in points.items()})
        parts.extend(corner_parts(side, sign, points))

    parts.extend([
        ("frame-rail", {"shape": "box", "min_mm": [-220, -245, 100], "max_mm": [220, 245, 135]}, []),
        ("frame-top", {"shape": "box", "min_mm": [-200, -255, 358], "max_mm": [200, 255, 372]}, []),
    ])
    commands = [{"session": SESSION, "request": {"command": "set_nodes", "nodes_mm": nodes}}]
    commands.extend(
        {"session": name, "request": {"command": "set_solid", "solid": {
            "name": name.replace("-", " ").title(), "base": shape, "operations": operations,
        }}}
        for name, shape, operations in parts
    )
    items = [{"id": name, "session": name} for name, _, _ in parts]
    commands.append({"session": SESSION, "request": assembly_request("FSAE rear suspension", items)})
    run_cad(cad, project, SESSION, {"command": "project_batch", "commands": commands})


def ground_roll_sample(sample, saved_placements, hardpoints):
    placements = sample["placements"]
    sides = ("left", "right")
    tyres = [placements[f"{side}-tyre"] for side in sides]
    centers = [transform_point(pose, hardpoints[side]["wheel"]) for side, pose in zip(sides, tyres)]

    def contacts(axes):
        result = []
        down = (0, 0, -1)
        for pose, center in zip(tyres, centers):
            axle = rotate(axes, pose["axes"][1])
            radial = unit(subtract(down, scale(axle, dot(down, axle))))
            shoulder = -math.copysign(90, axle[2]) if abs(axle[2]) > 1e-12 else 0
            result.append(add_vector(rotate(axes, center), add_vector(scale(radial, 230), scale(axle, shoulder))))
        return result

    low, high = -math.pi / 6, math.pi / 6
    for _ in range(45):
        roll = (low + high) / 2
        axes = euler_axes((roll, 0, 0))
        left, right = contacts(axes)
        if left[2] > right[2]:
            high = roll
        else:
            low = roll

    vertical_offset = (0, 0, -left[2])
    for item in saved_placements:
        pose = placements.get(item["id"], item["transform"])
        placements[item["id"]] = {
            "axes": tuple(rotate(axes, axis) for axis in pose["axes"]),
            "translation_mm": add_vector(rotate(axes, pose["translation_mm"]), vertical_offset),
        }

    for overlay in sample["overlays"].values():
        key = "position_mm" if "position_mm" in overlay else "origin_mm"
        overlay[key] = add_vector(rotate(axes, overlay[key]), vertical_offset)
        if "direction" in overlay:
            overlay["direction"] = rotate(axes, overlay["direction"])

    for side, contact in zip(sides, (left, right)):
        sample["overlays"][f"{side}_contact"] = {"position_mm": add_vector(contact, vertical_offset)}
    sample["metrics"]["body_roll"] = round(math.degrees(roll), 9)


def corner_parts(side, sign, points):
    def cylinder(start, end, diameter):
        start = tuple(round(value, 3) for value in start) if isinstance(start, tuple) else start
        end = tuple(round(value, 3) for value in end) if isinstance(end, tuple) else end
        return {"shape": "cylinder", "start_mm": start, "end_mm": end, "diameter_mm": diameter}

    def node(name):
        return {"node": f"{side}-{name}"}

    def add(name, shape, operations=None):
        parts.append((f"{side}-{name}", shape, operations or []))

    parts = []
    for fixed, ball in CONSTRAINTS:
        add(fixed, cylinder(node(fixed), node(ball), 16 if fixed == "toe-inner" else 18))

    upright = cylinder(node("lower-ball"), node("upper-ball"), 24)
    add("upright", upright)
    hub = cylinder((0, 501 * sign, 230), (0, 665 * sign, 230), 60)
    add("hub", hub)
    disk = cylinder((0, 615 * sign, 230), (0, 625 * sign, 230), 328)
    add("wheel-disc", disk)
    tyre = cylinder((0, 510 * sign, 230), (0, 690 * sign, 230), 460)
    tyre.update(shape="round_tube", wall_mm=65)
    add("tyre", tyre)

    upper = points["damper-top"]
    lower = points["damper-bottom"]
    axis = unit(subtract(lower, upper))
    body_end = add_vector(upper, scale(axis, 145))
    shaft_end = subtract(lower, scale(axis, 125))
    hollow = cylinder(add_vector(upper, scale(axis, 18)), add_vector(upper, scale(axis, 148)), 17)
    add("damper-body", cylinder(upper, body_end, 28), [{"op": "subtract", "tool": hollow}])
    add("damper-rod", cylinder(shaft_end, lower, 12))

    for mount, point in (("upper-mount", upper), ("lower-mount", lower)):
        start = add_vector(point, (0, 0, -8))
        end = add_vector(point, (0, 0, 8))
        bracket = cylinder(start, end, 23)
        bracket.update(shape="round_tube", wall_mm=4)
        if mount == "upper-mount":
            y_min, y_max = sorted((249 * sign, 270 * sign))
            support = {"shape": "box", "min_mm": [-51, y_min, 357], "max_mm": [-39, y_max, 373]}
        else:
            support = cylinder(add_vector(point, (0, 0, -31)), add_vector(point, (0, 0, -7)), 18)

        add(mount, bracket, [{"op": "add", "tool": support}])

    return parts


def make_sample(cad, project, hardpoints, sessions, regime, travel):
    right_travel = travel if regime == "heave" else -travel
    inputs = (("left", travel),) if regime == "bump" else (("left", travel), ("right", right_travel))
    placements = {}
    metrics = {}
    overlays = {}
    contact_lines = []
    try:
        for side, wheel_travel in inputs:
            points = hardpoints[side]
            state = solve_upright(points, wheel_travel)
            prefix = f"{side}_" if regime != "bump" else ""
            poses, readings, marks = solve_corner(cad, project, side, points, sessions, wheel_travel, state)
            placements.update(poses)
            metrics.update({prefix + key: round(reading, 9) for key, reading in readings.items()})
            overlays.update({prefix + key: mark for key, mark in marks.items()})
            if regime != "bump":
                contact_lines.append(projected_contact_line(points, poses[f"{side}-upright"]))
    except ValueError as error:
        return {"value": travel, "status": "failed", "diagnostic": str(error)}

    if regime != "bump":
        lines, conditioning = zip(*contact_lines)
        center = intersect_lines(*lines) if all(lines) else None
        metrics["roll_center_defined"] = int(center is not None)
        contact_sine = crossing_sine(*lines) if all(lines) else 0
        metrics["roll_center_crossing_sine"] = min(*conditioning, contact_sine)
        metrics["roll_center_lateral"], metrics["roll_center_height"] = center if center else (None, None)
        if center:
            rear_axle = hardpoints["left"]["wheel"][0]
            overlays["roll_center"] = {"position_mm": (rear_axle, *center)}

    sample = {"value": travel, "status": "solved", "placements": placements, "metrics": metrics, "overlays": overlays}
    endpoint_labels = {
        "bump": ("Full droop", "Full bump"),
        "heave": ("Both wheels droop", "Both wheels bump"),
        "roll": ("Left droop / right bump", "Left bump / right droop"),
    }
    low, high = endpoint_labels[regime]
    label = {-40: low, 0: "Nominal", 40: high}.get(travel)
    if label:
        sample["label"] = label

    return sample


def solve_corner(cad, project, side, points, sessions, travel, state):
    wheel = add_vector(points["wheel"], state[:3])
    axes = euler_axes(state[3:])
    upright = transform_between(IDENTITY, axes, points["wheel"], wheel)
    placements = {f"{side}-{key}": upright for key in ("upright", "hub", "wheel-disc", "tyre")}
    for level in ("upper", "lower"):
        pivot = points[f"{level}-front"]
        pivot_axis = subtract(points[f"{level}-aft"], pivot)
        tip = points[f"{level}-ball"]
        moved_tip = transform_point(upright, tip)
        arm = align(pivot, tip, pivot, moved_tip, pivot_axis)
        placements[f"{side}-{level}-front"] = arm
        placements[f"{side}-{level}-aft"] = arm

    toe_inner = points["toe-inner"]
    toe_outer = points["toe-outer"]
    moved_toe_outer = transform_point(upright, toe_outer)
    placements[f"{side}-toe-inner"] = align(toe_inner, toe_outer, toe_inner, moved_toe_outer, (0, 0, 1))
    lower_arm = placements[f"{side}-lower-front"]
    placements[f"{side}-lower-mount"] = lower_arm

    top = points["damper-top"]
    bottom = points["damper-bottom"]
    moved_bottom = transform_point(lower_arm, bottom)
    body = align(top, bottom, top, moved_bottom, (1, 0, 0))
    rod = align(bottom, top, moved_bottom, top, (1, 0, 0))
    placements[f"{side}-damper-body"] = body
    placements[f"{side}-damper-rod"] = rod

    length = norm(subtract(moved_bottom, top))
    collision_volume = check_clearance(cad, project, side, sessions, placements)
    inward_sign = -1 if side == "left" else 1
    metrics = {
        "toe": math.degrees(math.atan2(inward_sign * axes[0][1], axes[0][0])),
        "camber": math.degrees(math.asin(max(-1, min(1, inward_sign * axes[1][2])))),
        "damper_length": length,
        "damper_compression": norm(subtract(bottom, top)) - length,
        "upper_mount_error": norm(subtract(transform_point(body, top), top)),
        "lower_mount_error": norm(subtract(transform_point(rod, bottom), moved_bottom)),
        "constraint_error": max(abs(error) for error in residuals(points, travel, state)),
        "collision_volume": collision_volume,
    }
    overlays = {
        "wheel_centre": {"position_mm": wheel},
        "damper_axis": {"origin_mm": top, "direction": unit(subtract(moved_bottom, top))},
    }
    return placements, metrics, overlays


def projected_contact_line(points, upright):
    arm_lines = []
    for level in ("upper", "lower"):
        front = points[f"{level}-front"]
        aft = points[f"{level}-aft"]
        inner_midpoint = scale(add_vector(front, aft), 0.5)
        outer = transform_point(upright, points[f"{level}-ball"])
        arm_lines.append((inner_midpoint[1:], outer[1:]))

    conditioning = crossing_sine(*arm_lines)
    instant_center = intersect_lines(*arm_lines)
    if instant_center is None:
        return None, conditioning

    wheel = transform_point(upright, points["wheel"])
    wheel_axis = upright["axes"][1]
    down = (0, 0, -1)
    radial = subtract(down, scale(wheel_axis, dot(down, wheel_axis)))
    if norm(radial) < 1e-9:
        return None, 0

    radius = HARDPOINTS["wheel"][2]
    contact = add_vector(wheel, scale(unit(radial), radius))
    return (contact[1:], instant_center), conditioning


def crossing_sine(first, second):
    direction = subtract(first[1], first[0])
    other = subtract(second[1], second[0])
    length_product = norm(direction) * norm(other)
    if length_product == 0:
        return 0

    determinant = direction[0] * other[1] - direction[1] * other[0]
    return min(1, abs(determinant) / length_product)


def intersect_lines(first, second):
    start, end = first
    lead, tail = second
    direction = subtract(end, start)
    other = subtract(tail, lead)
    denominator = direction[0] * other[1] - direction[1] * other[0]
    if abs(denominator) <= 1e-9 * norm(direction) * norm(other):
        return None

    offset = subtract(lead, start)
    fraction = (offset[0] * other[1] - offset[1] * other[0]) / denominator
    return add_vector(start, scale(direction, fraction))


def solve_upright(points, travel):
    state = [0.0] * 6
    for _ in range(25):
        errors = residuals(points, travel, state)
        if max(abs(error) for error in errors) < 1e-7:
            return state

        columns = []
        for index in range(6):
            delta = 1e-4 if index < 3 else 1e-6
            trial = state[:]
            trial[index] += delta
            shifted = residuals(points, travel, trial)
            columns.append([(after - before) / delta for before, after in zip(errors, shifted)])

        matrix = [list(row) + [-error] for row, error in zip(zip(*columns), errors)]
        for column in range(6):
            pivot = max(range(column, 6), key=lambda row: abs(matrix[row][column]))
            matrix[column], matrix[pivot] = matrix[pivot], matrix[column]
            value = matrix[column][column]
            if abs(value) < 1e-10:
                raise ValueError("Upright constraint Jacobian is singular")

            matrix[column] = [entry / value for entry in matrix[column]]
            for row in range(6):
                if row != column:
                    weight = matrix[row][column]
                    matrix[row] = [a - b * weight for a, b in zip(matrix[row], matrix[column])]

        state = [value + row[-1] for value, row in zip(state, matrix)]

    raise ValueError("Upright constraints did not converge")


def residuals(points, travel, state):
    centre = points["wheel"]
    moved = add_vector(centre, state[:3])
    transform = transform_between(IDENTITY, euler_axes(state[3:]), centre, moved)
    residuals = [
        norm(subtract(transform_point(transform, points[moving]), points[fixed]))
        - norm(subtract(points[moving], points[fixed]))
        for fixed, moving in CONSTRAINTS
    ]
    residuals.append(state[2] - travel)
    return residuals


def check_clearance(cad, project, side, sessions, poses):
    moving = [f"{side}-damper-body", f"{side}-damper-rod"]
    nearby = [f"{side}-{key}" for key in ("upper-front", "upper-aft", "tyre")]
    nearby.extend(("frame-rail", "frame-top"))
    members = []
    for name in moving + nearby:
        item = {"id": name, "session": sessions[name]}
        if name in poses:
            pose = poses[name]
            item["translation_mm"] = [round(number, 3) for number in pose["translation_mm"]]
            item["rotation_deg"] = euler_angles(pose["axes"])

        members.append(item)

    run_cad(cad, project, CLEARANCE_SESSION, assembly_request("Damper clearance witnesses", members))
    result = run_cad(cad, project, CLEARANCE_SESSION, {
        "command": "check_assembly_clearance", "scopes": {"left": moving, "right": nearby},
    })
    return sum(pair["volume_mm3"] for pair in result["collisions"])


def snapshot_point(snapshot, side, name):
    prefix = f"node__{side}_" + name.replace("-", "_") + "__"
    return tuple(snapshot["parameters"][prefix + axis] for axis in "xyz")


def assembly_request(name, items):
    return {"command": "set_assembly", "assembly": {"name": name, "items": items}}


def run_cad(cad, project, session, request):
    argv = [str(cad), "--project", str(project), "--session", session]
    process = subprocess.run(argv, input=json.dumps(request), encoding="utf-8", capture_output=True, check=False)
    if not process.stdout.strip():
        raise RuntimeError(process.stderr)

    reply = json.loads(process.stdout)
    if not reply.get("ok"):
        failed = reply.get("failed_reply", reply)
        raise RuntimeError(f"{request['command']}: {failed}")

    return reply.get("result")


def align(start, end, new_start, new_end, roll):
    from_axes = basis(subtract(end, start), roll)
    to_axes = basis(subtract(new_end, new_start), roll)
    return transform_between(from_axes, to_axes, start, new_start)


def basis(direction, roll):
    x_axis = unit(direction)
    z_axis = unit(cross(x_axis, roll))
    return (x_axis, cross(z_axis, x_axis), z_axis)


def transform_between(from_axes, to_axes, source, target):
    axes = tuple(rotate(to_axes, row) for row in zip(*from_axes))
    return {"axes": axes, "translation_mm": subtract(target, rotate(axes, source))}


def transform_point(transform, point):
    return add_vector(rotate(transform["axes"], point), transform["translation_mm"])


def rotate(axes, point):
    return tuple(dot(axis, point) for axis in zip(*axes))


def euler_axes(angles):
    (sx, cx), (sy, cy), (sz, cz) = [(math.sin(a), math.cos(a)) for a in angles]
    return (
        (cz * cy, sz * cy, -sy),
        (cz * sy * sx - sz * cx, sz * sy * sx + cz * cx, cy * sx),
        (cz * sy * cx + sz * sx, sz * sy * cx - cz * sx, cy * cx),
    )


def euler_angles(axes):
    angles = (
        math.atan2(axes[1][2], axes[2][2]),
        math.atan2(-axes[0][2], math.hypot(*axes[0][:2])),
        math.atan2(axes[0][1], axes[0][0]),
    )
    return [math.degrees(angle) for angle in angles]


def add_vector(a, b):
    return tuple(x + y for x, y in zip(a, b))


def subtract(a, b):
    return tuple(x - y for x, y in zip(a, b))


def scale(vector, multiplier):
    return tuple(value * multiplier for value in vector)


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross(a, b):
    return (
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    )


def norm(vector):
    return math.sqrt(dot(vector, vector))


def unit(vector):
    return scale(vector, 1 / norm(vector))


if __name__ == "__main__":
    main()
