const measurementFormat = new Intl.NumberFormat(undefined, { maximumFractionDigits: 6, useGrouping: false });
const distanceFormat = new Intl.NumberFormat(undefined, { maximumFractionDigits: 3, useGrouping: false });
const offsetFormat = new Intl.NumberFormat(undefined, { maximumFractionDigits: 3, useGrouping: false, signDisplay: 'exceptZero' });
const svgNamespace = 'http://www.w3.org/2000/svg';
const perpendicularSnapRadius = 12;
const snapGlyphs = {
    center: 'M-7 0H7M0-7V7M4 0A4 4 0 1 1-4 0A4 4 0 1 1 4 0',
    rim: 'M5 0A5 5 0 1 1-5 0A5 5 0 1 1 5 0',
    endpoint: 'M-5-5H5V5H-5Z',
    midpoint: 'M0-6L6 5H-6Z',
    corner: 'M-5 5V-5H5',
    tangent: 'M-6 5H6M4 1A4 4 0 1 1-4 1A4 4 0 1 1 4 1',
    edge: 'M-5 0H5M0-5V5',
    perpendicular: 'M-6 6V-6M-6 6H6M-6 0H0V6',
    arc: 'M-5 4A6 6 0 0 1 5-4',
};

export class MeasurementOverlay {
    constructor(model) {
        this.model = model;
        this.overlay = document.querySelector('#measure-overlay');
        this.hoverLabel = document.querySelector('#measure-hover');
        this.panel = document.querySelector('#measure-panel');
        this.status = document.querySelector('#measure-status');
        this.inspectButton = document.querySelector('#measure-mode-inspect');
        this.distanceButton = document.querySelector('#measure-mode-distance');
        this.values = document.querySelector('#measure-values');
        this.distanceValues = document.querySelector('#measure-distance-values');
        this.distanceFields = ['total', 'x', 'y', 'z'].map(field => document.querySelector('#measure-distance-' + field));
        this.mode = null;
        this.target = null;
        this.targetKey = null;
        this.idleMessage = '';
        this.features = new Map();
        this.modelFeatures = null;
        this.hasSnaps = false;
        this.featureRequest = null;
        this.inspected = new Map();
        this.hover = null;
        this.snapHints = [];
        this.distanceStart = null;
        this.distanceEnd = null;
        this.dimensionButtons = new Map();
        this.featureMessage = '';

        this.inspectButton.addEventListener('click', () => this.toggleMode('inspect'));
        this.distanceButton.addEventListener('click', () => this.toggleMode('distance'));
    }

    setAvailable(available) {
        this.inspectButton.disabled = !available;
        this.distanceButton.disabled = !available;
        if (!available) this.setMode(null);
    }

    get active() {
        return this.mode !== null;
    }

    toggleMode(mode) {
        this.setMode(this.mode === mode ? null : mode);
        if (this.active) this.model.canvas.focus({ preventScroll: true });
    }

    setMode(mode) {
        if (this.mode === mode) return;

        const wasActive = this.active;
        this.mode = mode;
        this.inspectButton.setAttribute('aria-pressed', String(mode === 'inspect'));
        this.distanceButton.setAttribute('aria-pressed', String(mode === 'distance'));
        this.panel.hidden = !this.active;
        this.overlay.toggleAttribute('hidden', !this.active);
        this.model.canvas.toggleAttribute('data-measuring', this.active);

        if (wasActive === this.active) this.clear();
        else this.loadFeatures();
    }

    setTarget(target, idleMessage) {
        this.idleMessage = idleMessage;
        const key = target?.key ?? null;
        if (key === this.targetKey) {
            if (!target) this.updateReadout();
            return;
        }

        this.target = target;
        this.targetKey = key;
        this.modelFeatures = null;
        this.loadFeatures();
    }

    async loadFeatures() {
        this.featureRequest?.abort();
        this.featureRequest = null;
        this.features.clear();
        if (this.active && this.target) {
            this.modelFeatures ??= this.model.measurementFeatures(this.target.placement ?? null, this.target.transform);
        }
        const hasModelSnaps = this.active && Boolean(this.modelFeatures?.length);
        this.featureMessage = hasModelSnaps ? 'Click a feature to inspect. Ctrl-click to select more.' : 'Loading measurable features…';
        this.updateSnapAvailability();
        this.clear();
        if (!this.active || !this.target) return;

        const request = new AbortController();
        this.featureRequest = request;
        try {
            const { features } = await getMeasurement(this.target.session, request.signal);
            if (request.signal.aborted) return;

            this.features = new Map(features.map(feature => [feature.id, feature]));
            this.updateSnapAvailability();
            this.featureMessage = 'No selectable geometry.';
            if (this.hasSnaps) this.featureMessage = 'Click a feature to inspect. Ctrl-click to select more.';
        } catch (error) {
            if (request.signal.aborted) return;

            if (!hasModelSnaps) this.featureMessage = error.message;
        }
        this.updateReadout();
    }

    updateSnapAvailability() {
        const semanticSnaps = [...this.features.values()].some(feature => feature.pickable !== false && (feature.snap_points?.length || feature.snap_paths?.length));
        this.hasSnaps = this.active && Boolean(semanticSnaps || this.modelFeatures?.length);
    }

    clear() {
        this.inspected.clear();
        this.hover = null;
        this.snapHints = [];
        this.distanceStart = null;
        this.distanceEnd = null;
        this.updateReadout();
        this.paint();
    }

    move(clientX, clientY) {
        if (!this.hasSnaps) return;

        const projection = this.model.overlayProjection();
        const { hit, hints } = this.hitTest(clientX, clientY, projection, true);
        if (!hit && !this.hover && !hints.length && !this.snapHints.length) return;

        this.hover = hit;
        this.snapHints = hints;
        this.paint(projection);
        this.updateDistanceValues();
    }

    clearHover() {
        if (!this.hover && !this.snapHints.length) return;

        this.hover = null;
        this.snapHints = [];
        this.paint();
        this.updateDistanceValues();
    }

    cameraChanged() {
        if (!this.active) return;

        this.hover = null;
        this.snapHints = [];
        this.paint();
        this.updateDistanceValues();
    }

    pick(clientX, clientY, extend = false) {
        if (!this.active) return false;
        const keepTarget = Boolean(this.target) && (this.mode === 'distance' || extend);
        if (!this.hasSnaps) return keepTarget;

        const projection = this.model.overlayProjection();
        const { hit } = this.hitTest(clientX, clientY, projection);
        if (!hit) return keepTarget;

        if (this.mode === 'distance') this.pinDistance(hit, projection);
        else this.inspectFeature(hit.feature, projection, hit, extend);
        return true;
    }

    inspectFeature(feature, projection = null, snap = null, extend = false) {
        if (!extend) this.inspected.clear();
        if (this.inspected.has(feature)) {
            this.inspected.delete(feature);
        } else {
            this.inspected.set(feature, { snap, dimension: primaryDimension(feature) });
        }

        this.hover = null;
        this.snapHints = [];
        this.updateReadout();
        this.paint(projection);
    }

    pinDistance(snap, projection) {
        if (this.distanceStart && !this.distanceEnd) {
            this.distanceEnd = snap;
        } else {
            this.distanceStart = { ...snap, edgeDirection: startEdgeDirection(snap) };
            this.distanceEnd = null;
        }

        this.hover = null;
        this.snapHints = [];
        this.updateReadout();
        this.paint(projection);
    }

    updateReadout() {
        if (!this.active) return;

        this.updateDistanceValues();
        const focused = [...this.dimensionButtons].find(([, button]) => button === document.activeElement)?.[0];
        this.dimensionButtons.clear();
        if (this.mode === 'distance' && this.hasSnaps) {
            if (this.distanceEnd) this.status.textContent = 'Distance pinned. Pick a new start or press Esc.';
            else if (this.distanceStart) this.status.textContent = 'Pick the second point. Esc clears.';
            else this.status.textContent = 'Pick two points on the part.';
            this.values.replaceChildren();
            return;
        }
        if (!this.inspected.size) {
            this.status.textContent = this.target ? this.featureMessage : this.idleMessage;
            this.values.replaceChildren();
            return;
        }

        const multiple = this.inspected.size > 1;
        const first = this.inspected.keys().next().value;
        const label = inspectionLabel(first);
        this.status.textContent = multiple ? this.inspected.size + ' features selected' : label;
        const sections = [];
        for (const [feature, selection] of this.inspected) {
            const rows = this.inspectionRows(feature, selection);
            if (!multiple) {
                if (rows) sections.push(rows);
                continue;
            }

            const section = document.createElement('section');
            const heading = document.createElement('h3');
            heading.textContent = inspectionLabel(feature);
            section.append(heading);
            if (rows) section.append(rows);
            sections.push(section);
        }
        this.values.replaceChildren(...sections);
        this.dimensionButtons.get(focused)?.focus({ preventScroll: true });
    }

    inspectionRows(feature, selection) {
        const { dimensions } = feature;
        const { snap, dimension: witness } = selection;
        const rows = dimensions.flatMap(dimension => {
            const term = document.createElement('dt');
            const button = document.createElement('button');
            button.type = 'button';
            button.textContent = dimension.label;
            button.setAttribute('aria-pressed', String(dimension === witness));
            button.addEventListener('click', () => this.selectDimension(feature, dimension));
            this.dimensionButtons.set(dimension, button);
            term.append(button);
            const value = document.createElement('dd');
            value.textContent = formatMeasurement(dimension.value_mm);
            return [term, value];
        });
        if (!dimensions.length && snap?.kind === 'corner') {
            for (const [axis, coordinate] of snap.point_mm.entries()) {
                const term = document.createElement('dt');
                term.textContent = 'Part ' + 'XYZ'[axis];
                const value = document.createElement('dd');
                value.textContent = formatOffset(coordinate);
                rows.push(term, value);
            }
        }
        if (!rows.length) return null;

        const list = document.createElement('dl');
        list.className = 'measure-rows';
        list.append(...rows);
        return list;
    }

    updateDistanceValues() {
        const dimension = this.distanceDimension();
        this.distanceValues.hidden = !dimension;
        if (!dimension) return;

        const total = formatDimension(dimension);
        const prefix = dimension.approximate ? '≈ ' : '';
        const values = [total, ...dimension.offsets.map(offset => prefix + formatOffset(offset))];
        values.forEach((value, index) => {
            if (this.distanceFields[index].textContent !== value) this.distanceFields[index].textContent = value;
        });
    }

    distanceDimension() {
        if (this.mode !== 'distance' || !this.distanceStart) return null;

        const end = this.distanceEnd ?? this.hover;
        if (!end) return null;

        const from = this.distanceStart.point_mm;
        const to = end.point_mm;
        const offsets = to.map((value, axis) => value - from[axis]);
        const approximate = Boolean(this.distanceStart.approximate || end.approximate);
        return { kind: 'distance', value_mm: Math.hypot(...offsets), from_mm: from, to_mm: to, offsets, approximate };
    }

    selectDimension(feature, dimension) {
        const selection = this.inspected.get(feature);
        if (!selection) return;

        selection.dimension = dimension;
        for (const choice of feature.dimensions) {
            this.dimensionButtons.get(choice).setAttribute('aria-pressed', String(choice === dimension));
        }
        this.paint();
    }

    hitTest(clientX, clientY, projection, showHints = false) {
        const x = clientX - projection.rect.left;
        const y = clientY - projection.rect.top;
        const project = point => projection.projectDetail(this.worldPoint(point));
        const start = this.mode === 'distance' && !this.distanceEnd ? this.distanceStart : null;
        const candidates = [];
        const nearby = [];
        for (const feature of [...this.features.values(), ...(this.modelFeatures ?? [])]) {
            if (feature.pickable === false) continue;

            const fallback = feature.source === 'model_mesh' ? 0.8 : 0;
            for (const snap of feature.snap_points ?? []) {
                const detail = project(snap.point_mm);
                if (!detail) continue;

                const distance = Math.hypot(detail.x - x, detail.y - y);
                if (distance > (showHints ? 32 : 10)) continue;

                const candidate = { ...snap, feature, detail, score: distance * 0.65 - 2 + fallback };
                if (distance <= 10) candidates.push(candidate);
                if (showHints) nearby.push(candidate);
            }

            for (const path of feature.snap_paths ?? []) {
                const points = path.points_mm;
                const projected = points.map(project);
                const approximate = path.approximate || feature.approximate;
                for (let index = 1; index < points.length; index += 1) {
                    const a = projected[index - 1];
                    const b = projected[index];
                    if (!a || !b) continue;

                    const from = points[index - 1];
                    const to = points[index];
                    if (start && !approximate) {
                        const snaps = perpendicularCandidates(start, from, to);
                        for (const snap of snaps) {
                            const detail = project(snap.point_mm);
                            if (!detail) continue;

                            const distance = Math.hypot(detail.x - x, detail.y - y);
                            if (distance > perpendicularSnapRadius) continue;

                            const bias = snap.rightAngle === 'start' ? 0.25 : 0;
                            const score = distance * 0.17 - 3 + bias + fallback * 0.1;
                            candidates.push({ ...snap, detail, feature, segment: [a, b], score });
                        }
                    }

                    const hit = closestOnSegment(x, y, a, b);
                    if (!hit || hit.distance > 8) continue;

                    const t = hit.factor * a.w / ((1 - hit.factor) * b.w + hit.factor * a.w);
                    const point_mm = interpolate(from, to, t);
                    const detail = project(point_mm);
                    if (detail) candidates.push({ kind: path.kind, label: path.label, feature, point_mm, detail, segment: [a, b], score: hit.distance + fallback, approximate });
                }
            }
        }

        const visible = candidate => {
            candidate.visible ??= visibleCandidate(candidate, projection, project);
            return candidate.visible;
        };
        candidates.sort(compareSnaps);
        const hit = candidates.find(visible) ?? null;
        const hints = [];
        nearby.sort(compareSnaps);
        for (const node of nearby) {
            if (hit && nearbyScreenPoint(hit, node)) continue;
            if (hints.some(hint => nearbyScreenPoint(hint, node))) continue;
            if (!visible(node)) continue;

            hints.push(node);
            if (hints.length === 4) break;
        }
        return { hit, hints };
    }

    worldPoint(point) {
        const transform = this.target?.transform;
        if (!transform) return point;

        const { axes, translation_mm } = transform;
        return translation_mm.map((value, axis) => value + point[0] * axes[0][axis] + point[1] * axes[1][axis] + point[2] * axes[2][axis]);
    }

    paint(projection = null) {
        this.hoverLabel.hidden = !this.active || !this.hover;
        if (!this.active || (!this.hover && !this.inspected.size && !this.distanceStart && !this.snapHints.length)) {
            this.overlay.replaceChildren();
            return;
        }

        projection ??= this.model.overlayProjection();
        const project = point => projection.project(this.worldPoint(point));
        const graphics = this.mode === 'distance' ? this.paintDistance(project, projection.rect) : this.paintInspection(project, projection.rect);
        for (const hint of this.snapHints) graphics.push(snapGlyph(hint, [hint.detail.x, hint.detail.y], 'hint'));
        if (this.hover) {
            const trace = snapTrace(this.hover);
            if (trace) graphics.push(...trace);

            graphics.push(snapGlyph(this.hover, [this.hover.detail.x, this.hover.detail.y]));
            this.showHoverLabel(projection.rect);
        }
        this.overlay.replaceChildren(...graphics);
    }

    paintDistance(project, rect) {
        const graphics = [];
        const dimension = this.distanceDimension();
        if (dimension) graphics.push(...dimensionGraphics(dimension, project, rect, !this.distanceEnd));

        const target = this.distanceEnd ?? this.hover;
        for (const snap of [this.distanceStart, this.distanceEnd]) {
            if (!snap) continue;

            const point = project(snap.point_mm);
            if (!point) continue;

            const showsStartAngle = snap === this.distanceStart && target?.rightAngle === 'start';
            const marker = showsStartAngle ? { ...snap, kind: 'perpendicular' } : snap;
            graphics.push(snapGlyph(marker, point, 'pinned'));
        }
        return graphics;
    }

    paintInspection(project, rect) {
        const marks = new Map();
        for (const [feature, { dimension }] of this.inspected) {
            if (this.inspected.size === 1) {
                for (const related of feature.dimensions) {
                    const reference = this.features.get(related.reference_id);
                    if (reference) marks.set(reference, 'measure-reference');
                }
            }
            const reference = this.features.get(dimension?.reference_id);
            if (reference) marks.set(reference, 'measure-active-reference');
        }
        for (const feature of this.inspected.keys()) marks.set(feature, 'measure-selected');
        if (this.hover && !marks.has(this.hover.feature)) marks.set(this.hover.feature, 'measure-hovered');

        const graphics = [];
        for (const [feature, style] of marks) {
            const outlines = projectedOutlines(feature, project);
            for (const outline of outlines) {
                if (outline.length < 2 || outline.some(point => !point)) continue;

                const points = outline.map(point => point.join(',')).join(' ');
                const outlineStyle = feature.pickable === false ? 'measure-bounds' : style;
                if (style !== 'measure-reference' && feature.pickable !== false) graphics.push(svg('polyline', 'measure-backing', { points }));
                graphics.push(svg('polyline', outlineStyle, { points }));
            }
        }
        const labels = [];
        for (const { dimension, snap } of this.inspected.values()) {
            if (dimension) graphics.push(...dimensionGraphics(dimension, project, rect, false, labels));
            if (!snap) continue;

            const point = project(snap.point_mm);
            if (!point) continue;

            graphics.push(snapGlyph(snap, point, 'pinned'));
            if (!dimension && snap.kind === 'corner') {
                const coordinates = snap.point_mm.map(value => distanceFormat.format(value));
                placeInspectionLabel('(' + coordinates.join(', ') + ') mm', point, [0, -17], rect, labels);
            }
        }
        for (const { text, x, y } of labels) {
            graphics.push(valueLabel(text, x, y));
        }

        return graphics;
    }

    showHoverLabel(rect) {
        const { feature, detail: { x, y }, label } = this.hover;
        const dimension = this.mode === 'inspect' ? primaryDimension(feature) : null;
        const value = dimension ? ' · ' + formatDimension(dimension) : '';
        const snap = label && label !== feature.label ? ' · ' + label : '';
        const approximate = this.hover.approximate ? ' · Approximate' : '';
        this.hoverLabel.textContent = feature.label + snap + value + approximate;

        const left = Math.max(4, Math.min(rect.width - this.hoverLabel.offsetWidth - 4, x + 12));
        const top = Math.max(4, Math.min(rect.height - this.hoverLabel.offsetHeight - 4, y + 12));
        this.hoverLabel.style.left = left + 'px';
        this.hoverLabel.style.top = top + 'px';
    }
}

async function getMeasurement(session, signal) {
    const query = new URLSearchParams({ session });

    const response = await fetch('/api/measure?' + query, { signal });
    const data = await response.json();
    if (!response.ok || !data.ok) throw new Error(data.error || 'Could not read measurements.');

    return data.result;
}

function primaryDimension(feature) {
    return feature?.dimensions[0];
}

function inspectionLabel(feature) {
    return feature.approximate ? feature.label + ' · Approximate' : feature.label;
}

function formatMeasurement(value) {
    return measurementFormat.format(value) + ' mm';
}

function formatOffset(value) {
    return offsetFormat.format(value) + ' mm';
}

function formatDimension(dimension) {
    if (dimension.kind === 'distance' && dimension.offsets) {
        const prefix = dimension.approximate ? '≈ ' : '';
        return prefix + distanceFormat.format(dimension.value_mm) + ' mm';
    }

    const value = formatMeasurement(dimension.value_mm);
    if (dimension.kind === 'diameter') return 'Ø ' + value;
    if (dimension.kind === 'radius') return 'R ' + value;
    return value;
}

function projectedOutlines(feature, project) {
    if (feature.outlines_mm?.length) return feature.outlines_mm.map(outline => outline.map(project));

    const outline = feature.outline_mm.map(project);
    if (feature.kind === 'hole' && outline.length) outline.push(outline[0]);
    return [outline];
}

function interpolate(a, b, t) {
    return a.map((value, axis) => value + (b[axis] - value) * t);
}

function vectorBetween(from, to) {
    return to.map((value, axis) => value - from[axis]);
}

function dot(a, b) {
    return a.reduce((sum, value, axis) => sum + value * b[axis], 0);
}

function startEdgeDirection(snap) {
    for (const path of snap.feature.snap_paths ?? []) {
        if (path.approximate || snap.feature.approximate) continue;

        const points = path.points_mm;
        for (let index = 1; index < points.length; index += 1) {
            const from = points[index - 1];
            const to = points[index];
            const edge = vectorBetween(from, to);
            const length = Math.hypot(...edge);
            if (length === 0) continue;

            const t = dot(vectorBetween(from, snap.point_mm), edge) / (length * length);
            if (t < -1e-8 || t > 1 + 1e-8) continue;

            const onEdge = interpolate(from, to, t);
            if (Math.hypot(...vectorBetween(onEdge, snap.point_mm)) < 1e-6) {
                return edge.map(value => value / length);
            }
        }
    }
    return null;
}

function perpendicularCandidates(start, from, to) {
    const edge = vectorBetween(from, to);
    const length = Math.hypot(...edge);
    if (length === 0) return [];

    const offset = vectorBetween(from, start.point_mm);
    const snaps = [];
    const add = (t, kind, label, rightAngle) => {
        if (t < -1e-8 || t > 1 + 1e-8) return;

        const point_mm = interpolate(from, to, Math.max(0, Math.min(1, t)));
        if (Math.hypot(...vectorBetween(start.point_mm, point_mm)) < 1e-6) return;

        snaps.push({ kind, label, rightAngle, point_mm });
    };
    add(dot(offset, edge) / (length * length), 'perpendicular', 'Perpendicular to target edge', 'end');

    if (start.edgeDirection) {
        const projection = dot(edge, start.edgeDirection);
        if (Math.abs(projection) > length * 1e-8) {
            add(dot(offset, start.edgeDirection) / projection, 'edge', 'Perpendicular to starting edge', 'start');
        }
    }
    return snaps;
}

function compareSnaps(a, b) {
    return (a.score - b.score) || (b.detail.depth - a.detail.depth);
}

function nearbyScreenPoint(a, b) {
    return Math.hypot(a.detail.x - b.detail.x, a.detail.y - b.detail.y) < 4;
}

function visibleCandidate(candidate, projection, project) {
    if (!projection.isVisible(candidate.detail)) return false;
    if (!candidate.visibility_probe_mm) return true;

    const probe = project(candidate.visibility_probe_mm);
    if (probe && projection.isVisible(probe)) return true;

    const [x, y, z] = candidate.point_mm;
    const [rimX, rimY] = candidate.visibility_probe_mm;
    const radius = Math.hypot(rimX - x, rimY - y);
    const rims = candidate.feature.snap_points ?? [];
    return rims.some(snap => {
        if (snap.kind !== 'rim') return false;

        const [sx, sy, sz] = snap.point_mm;
        if (Math.abs(sz - z) > 1e-5 || Math.abs(Math.hypot(sx - x, sy - y) - radius) > 1e-5) return false;

        const alternate = project(snap.point_mm);
        return Boolean(alternate && projection.isVisible(alternate));
    });
}

function closestOnSegment(x, y, a, b) {
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const lengthSquared = dx * dx + dy * dy;
    if (lengthSquared === 0) return null;

    const factor = Math.max(0, Math.min(1, ((x - a.x) * dx + (y - a.y) * dy) / lengthSquared));
    const distance = Math.hypot(x - a.x - factor * dx, y - a.y - factor * dy);
    return { factor, distance };
}

function snapTrace(snap) {
    if (!snap.segment) return null;

    const { x, y } = snap.detail;
    const [a, b] = snap.segment;
    const clip = end => {
        const length = Math.hypot(end.x - x, end.y - y);
        const factor = length > 22 ? 22 / length : 1;
        return [x + (end.x - x) * factor, y + (end.y - y) * factor];
    };
    const [x1, y1] = clip(a);
    const [x2, y2] = clip(b);
    const line = { x1, y1, x2, y2 };
    return [svg('line', 'measure-backing', line), svg('line', 'measure-snap-trace', line)];
}

function snapGlyph(snap, [x, y], state = 'active') {
    const path = { d: snapGlyphs[snap.kind] ?? 'M0-6L6 0 0 6-6 0Z' };
    const source = snap.feature.source === 'model_mesh' ? 'model_mesh' : 'native';
    const glyph = svg('g', 'measure-snap', { transform: 'translate(' + x + ' ' + y + ')', 'data-snap-kind': snap.kind, 'data-snap-state': state, 'data-snap-source': source });
    glyph.append(svg('path', 'measure-snap-backing', path), svg('path', 'measure-snap-foreground', path));
    return glyph;
}

function dimensionGraphics(dimension, project, rect, preview = false, labels = null) {
    const from = project(dimension.from_mm);
    const to = project(dimension.to_mm);
    if (!from || !to) return [];

    const dx = to[0] - from[0];
    const dy = to[1] - from[1];
    const length = Math.hypot(dx, dy);
    const graphics = [];
    if (length >= 4) {
        const line = { x1: from[0], y1: from[1], x2: to[0], y2: to[1] };
        graphics.push(svg('line', 'measure-backing', line), svg('line', preview ? 'measure-witness measure-witness-preview' : 'measure-witness', line));
        for (const [cx, cy] of [from, to]) graphics.push(svg('circle', 'measure-endpoint', { cx, cy, r: 3 }));
    }

    const direction = dx < 0 ? -1 : 1;
    const anchor = [(from[0] + to[0]) / 2, (from[1] + to[1]) / 2];
    const offset = length >= 4 ? [dy * 16 * direction / length, -dx * 16 * direction / length] : [0, -17];
    const text = formatDimension(dimension);
    if (labels) {
        placeInspectionLabel(text, anchor, offset, rect, labels);
        return graphics;
    }

    const x = anchor[0] + offset[0];
    const y = anchor[1] + offset[1];
    if (length < 12 || x < 48 || x > rect.width - 48 || y < 18 || y > rect.height - 18) return graphics;

    graphics.push(valueLabel(text, x, y));
    return graphics;
}

function placeInspectionLabel(text, [x, y], preferred, rect, labels) {
    if (x < 0 || x > rect.width || y < 0 || y > rect.height) return;

    const halfWidth = Math.min(text.length * 4 + 5, rect.width / 2);
    const offsets = [preferred, [0, -17], [0, 17], [halfWidth + 10, 0], [-halfWidth - 10, 0], [0, -36], [0, 36]];
    const positions = offsets.map(([dx, dy]) => ({
        text,
        x: Math.max(halfWidth, Math.min(rect.width - halfWidth, x + dx)),
        y: Math.max(10, Math.min(rect.height - 10, y + dy)),
        halfWidth,
    }));
    const available = positions.find(position => labels.every(label => {
        return Math.abs(position.x - label.x) >= halfWidth + label.halfWidth || Math.abs(position.y - label.y) >= 17;
    }));
    labels.push(available ?? positions[0]);
}

function valueLabel(text, x, y) {
    const label = svg('text', 'measure-value', { x, y });
    label.textContent = text;
    return label;
}

function svg(name, style, attributes) {
    const element = document.createElementNS(svgNamespace, name);
    element.setAttribute('class', style);
    for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
    return element;
}
