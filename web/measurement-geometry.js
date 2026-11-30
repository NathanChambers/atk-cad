const cornerCosine = Math.cos(Math.PI / 8);
const straightCosine = 1 - 1e-10;

export function meshMeasurementFeatures(mesh, transform) {
    const vertices = mesh.vertices.map(point => sourcePoint(point, transform));
    const neighbors = new Map();
    for (const [a, b] of mesh.edges) {
        if (a === b || distance(vertices[a], vertices[b]) < 1e-8) continue;

        addNeighbor(neighbors, a, b);
        addNeighbor(neighbors, b, a);
    }
    removeProfileFacetSeams(mesh, vertices, neighbors);

    const corners = new Set();
    for (const [vertex, adjacent] of neighbors) {
        if (adjacent.length !== 2) {
            corners.add(vertex);
            continue;
        }

        const turn = turnCosine(vertices[adjacent[0]], vertices[vertex], vertices[adjacent[1]]);
        if (turn < straightCosine && !hasSmoothContinuation(vertex, vertices, neighbors)) corners.add(vertex);
    }

    const walked = new Set();
    const runs = [];
    for (const start of [...corners, ...neighbors.keys()]) {
        for (const next of neighbors.get(start)) {
            if (walked.has(edgeKey(start, next))) continue;

            runs.push(walkRun(start, next, corners, neighbors, walked));
        }
    }

    const edges = runs.map((run, index) => edgeFeature(run, vertices, index + 1));
    const points = [...corners].map((vertex, index) => cornerFeature(vertex, neighbors.get(vertex), vertices, index + 1));
    return [...edges, ...points];
}

function walkRun(start, next, corners, neighbors, walked) {
    const path = [start];
    let previous = start;
    let current = next;
    while (!walked.has(edgeKey(previous, current))) {
        walked.add(edgeKey(previous, current));
        path.push(current);
        if (current === start || corners.has(current)) break;

        const forward = neighbors.get(current).find(vertex => vertex !== previous);
        previous = current;
        current = forward;
    }
    return path;
}

function edgeFeature(run, vertices, number) {
    const points = run.map(vertex => vertices[vertex]);
    const closed = run[0] === run.at(-1);
    const outline = points.filter((point, index) => index === 0 || index === points.length - 1 || turnCosine(points[index - 1], point, points[index + 1]) < straightCosine);
    const straight = outline.length === 2 && !closed;
    const [from, to] = [outline[0], outline.at(-1)];
    const midpoint = straight ? interpolate(from, to, 0.5) : outline[Math.floor(outline.length / 2)];
    const approximate = straight ? {} : { approximate: true };
    const dimensions = straight ? [{ kind: 'length', label: 'Edge length', source: 'model_mesh', value_mm: distance(from, to), from_mm: from, to_mm: to }] : [];
    const snaps = straight ? [snapPoint('midpoint', 'Edge midpoint', midpoint)] : [];

    return {
        id: 'mesh:edge:' + number,
        kind: 'edge',
        label: straight ? 'Straight edge' : 'Curved edge',
        anchor_mm: midpoint,
        outline_mm: outline,
        dimensions,
        snap_points: snaps,
        snap_paths: [{ kind: 'edge', label: straight ? 'Straight edge' : 'Curved edge', points_mm: outline, ...approximate }],
        pairable: false,
        source: 'model_mesh',
        ...approximate,
    };
}

function cornerFeature(vertex, adjacent, vertices, number) {
    const point = vertices[vertex];
    const outlines = adjacent.map(index => {
        const neighbor = vertices[index];
        const factor = Math.min(0.3, 4 / distance(point, neighbor));
        return [point, interpolate(point, neighbor, factor)];
    });

    return {
        id: 'mesh:corner:' + number,
        kind: 'corner',
        label: 'Corner',
        anchor_mm: point,
        outline_mm: outlines[0],
        outlines_mm: outlines,
        dimensions: [],
        snap_points: [snapPoint('corner', 'Corner', point)],
        pairable: false,
        source: 'model_mesh',
    };
}

function hasSmoothContinuation(vertex, vertices, neighbors) {
    const adjacent = neighbors.get(vertex);
    if (adjacent?.length !== 2) return false;

    const [before, after] = adjacent;
    const center = vertices[vertex];
    const incoming = subtract(center, vertices[before]);
    const outgoing = subtract(vertices[after], center);
    const turn = cosine(incoming, outgoing);
    if (turn < cornerCosine || turn >= straightCosine) return false;

    const axis = cross(incoming, outgoing);
    const previous = otherNeighbor(neighbors, before, vertex);
    if (previous !== undefined) {
        const direction = subtract(vertices[before], vertices[previous]);
        if (continuesTurn(direction, incoming, axis)) return true;
    }

    const next = otherNeighbor(neighbors, after, vertex);
    return next !== undefined && continuesTurn(outgoing, subtract(vertices[next], vertices[after]), axis);
}

function otherNeighbor(neighbors, vertex, exclude) {
    const adjacent = neighbors.get(vertex);
    if (adjacent?.length === 2) return adjacent.find(index => index !== exclude);
}

function continuesTurn(incoming, outgoing, axis) {
    const turn = cosine(incoming, outgoing);
    return turn >= cornerCosine && turn < straightCosine && cosine(cross(incoming, outgoing), axis) > 0.5;
}

function removeProfileFacetSeams(mesh, vertices, neighbors) {
    if (mesh.primary_triangles === undefined) return;

    // Profile previews draw longitudinal lines between sampled facets of rounded walls.
    const rim = new Map();
    const seamCandidates = new Map();
    for (const [a, b] of mesh.edges) {
        const [x, y] = subtract(vertices[b], vertices[a]);
        if (Math.hypot(x, y) < 1e-8) {
            seamCandidates.set(edgeKey(a, b), { a, b, normal: null });
        } else {
            addNeighbor(rim, a, b);
            addNeighbor(rim, b, a);
        }
    }
    for (const [a, b, c] of mesh.triangles) {
        const candidates = [edgeKey(a, b), edgeKey(b, c), edgeKey(c, a)].map(key => seamCandidates.get(key)).filter(Boolean);
        if (!candidates.length) continue;

        const normal = cross(subtract(vertices[b], vertices[a]), subtract(vertices[c], vertices[a]));
        for (const candidate of candidates) {
            if (!candidate.normal) {
                candidate.normal = normal;
                continue;
            }

            const angle = cosine(candidate.normal, normal);
            const { a, b } = candidate;
            if (angle >= straightCosine || (angle >= cornerCosine && hasSmoothContinuation(a, vertices, rim))) {
                removeNeighbor(neighbors, a, b);
                removeNeighbor(neighbors, b, a);
            }
        }
    }
}

function addNeighbor(neighbors, vertex, adjacent) {
    if (!neighbors.has(vertex)) neighbors.set(vertex, []);
    const list = neighbors.get(vertex);
    if (!list.includes(adjacent)) list.push(adjacent);
}

function removeNeighbor(neighbors, vertex, adjacent) {
    const list = neighbors.get(vertex)?.filter(index => index !== adjacent);
    if (list?.length) neighbors.set(vertex, list);
    else neighbors.delete(vertex);
}

function edgeKey(a, b) {
    return a < b ? a + ':' + b : b + ':' + a;
}

function sourcePoint(point, transform) {
    if (!transform) return point;

    const { axes, translation_mm } = transform;
    const relative = subtract(point, translation_mm);
    return axes.map(axis => dot(relative, axis));
}

function snapPoint(kind, label, point_mm) {
    return { kind, label, point_mm };
}

function interpolate(from, to, factor) {
    return from.map((value, axis) => value + (to[axis] - value) * factor);
}

function subtract(a, b) {
    return a.map((value, axis) => value - b[axis]);
}

function distance(a, b) {
    return Math.hypot(...subtract(a, b));
}

function turnCosine(a, b, c) {
    return cosine(subtract(b, a), subtract(c, b));
}

function cosine(a, b) {
    return dot(a, b) / (Math.hypot(...a) * Math.hypot(...b));
}

function dot(a, b) {
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}

function cross(a, b) {
    return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
}
