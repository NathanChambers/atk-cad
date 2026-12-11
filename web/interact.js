const svgNamespace = 'http://www.w3.org/2000/svg';
const positionFormat = new Intl.NumberFormat(undefined, { maximumFractionDigits: 3, useGrouping: false });
const radians = Math.PI / 180;

export class AssemblyInteraction {
    constructor(model, activeChanged) {
        this.model = model;
        this.activeChanged = activeChanged;
        this.button = document.querySelector('#interact-open');
        this.panel = document.querySelector('#interact-panel');
        this.overlay = document.querySelector('#interact-overlay');
        this.nodeLayer = document.querySelector('#interact-nodes');
        this.jointName = document.querySelector('#interact-joint');
        this.slider = document.querySelector('#interact-position');
        this.output = document.querySelector('#interact-value');
        this.status = document.querySelector('#interact-status');
        this.contact = document.querySelector('#interact-contact');
        this.active = false;
        this.session = null;
        this.revision = null;
        this.joints = new Map();
        this.nodes = new Map();
        this.labels = new Map();
        this.savedPose = {};
        this.pose = {};
        this.joint = null;
        this.guide = null;
        this.handle = null;
        this.sections = [];
        this.range = null;
        this.rangeStart = 0;
        this.request = null;
        this.drag = null;

        this.button.addEventListener('click', () => this.active ? this.close() : this.open());
        this.slider.addEventListener('input', () => this.moveTo(this.slider.valueAsNumber));
        this.slider.addEventListener('keydown', event => this.sliderKey(event));
    }

    setTarget(session, joints = [], pose = {}, labels = new Map(), revision = null) {
        this.close();
        this.session = session;
        this.revision = revision;
        this.joints = new Map(joints.map(joint => [joint.id, joint]));
        this.labels = labels;
        this.savedPose = Object.fromEntries(joints.map(joint => [joint.id, pose[joint.id] ?? 0]));
        this.pose = { ...this.savedPose };
        this.button.hidden = !this.joints.size;
        this.nodes.clear();
        for (const joint of joints) {
            const node = document.createElement('button');
            const description = this.describeJoint(joint);
            node.type = 'button';
            node.hidden = true;
            node.className = 'interact-node';
            node.dataset.joint = joint.id;
            node.title = description;
            node.setAttribute('aria-label', 'Activate ' + description);
            const icon = svg('svg', { viewBox: '0 0 24 24', 'aria-hidden': 'true' });
            const path = joint.kind === 'revolute' ? 'M19 10a7 7 0 1 0-2 7m2-11v4h-4' : 'M12 4v16m-4-12 4-4 4 4m-8 8 4 4 4-4';
            icon.append(svg('path', { d: path }));
            node.append(icon);
            node.addEventListener('click', () => {
                this.model.canvas.focus({ preventScroll: true });
                void this.selectJoint(joint.id);
            });
            this.nodes.set(joint.id, node);
        }
        this.nodeLayer.replaceChildren(...this.nodes.values());
    }

    open(joint = null, pose = null) {
        if (this.active || !this.joints.size) return;

        this.active = true;
        this.panel.hidden = false;
        this.button.setAttribute('aria-pressed', 'true');
        this.activeChanged(true);
        if (pose) this.restorePose(pose);
        const first = this.joints.has(joint) ? joint : this.joints.keys().next().value;
        void this.selectJoint(first);
    }

    close() {
        if (!this.active) return;

        this.active = false;
        this.request?.abort();
        this.request = null;
        this.slider.removeAttribute('aria-busy');
        this.cancelDrag();
        this.joint = null;
        this.guide = null;
        this.range = null;
        this.pose = { ...this.savedPose };
        this.panel.hidden = true;
        this.button.setAttribute('aria-pressed', 'false');
        this.model.setMotionPreview(new Map());
        this.paint();
        this.activeChanged(false);
    }

    async selectJoint(id) {
        const joint = this.joints.get(id);
        if (!this.active || !joint) return;

        this.request?.abort();
        this.cancelDrag();
        const request = new AbortController();
        this.request = request;
        this.joint = joint;
        this.jointName.textContent = this.describeJoint(joint);
        this.range = null;
        this.rangeStart = this.pose[id];
        this.guide = this.makeGuide(joint);
        this.slider.disabled = true;
        this.slider.setAttribute('aria-busy', 'true');
        this.status.textContent = 'Checking reachable motion…';
        this.updateReadout();
        this.paint();

        try {
            const query = new URLSearchParams({ session: this.session, joint: id, pose: JSON.stringify(this.pose) });
            const response = await fetch('/api/motion?' + query, { signal: request.signal });
            const data = await response.json();
            if (this.request !== request) return;
            if (!response.ok || !data.ok) throw new Error(data.error || 'Could not check joint motion.');
            if (this.revision && data.revision && this.revision !== data.revision) {
                throw new Error('The assembly changed. Waiting for the viewer to reload it.');
            }

            const { min, max, step = joint.step } = data.result;
            if (!Number.isFinite(min) || !Number.isFinite(max) || min > this.rangeStart || max < this.rangeStart || !Number.isFinite(step) || step <= 0) {
                throw new Error('The motion check returned an invalid range.');
            }

            this.range = { ...data.result, min, max, step };
            this.slider.min = String(min);
            this.slider.max = String(max);
            this.slider.step = 'any';
            this.slider.disabled = min === max;
            const span = formatPosition(min, joint.kind) + ' to ' + formatPosition(max, joint.kind);
            this.status.textContent = min === max ? 'No clear motion from this pose.' : 'Checked range ' + span;
        } catch (error) {
            if (this.request !== request) return;

            this.status.textContent = error.message;
        }
        this.request = null;
        this.slider.removeAttribute('aria-busy');
        this.updateReadout();
        this.paint();
    }

    updateReadout() {
        if (!this.joint) return;

        const position = this.pose[this.joint.id];
        const text = formatPosition(position, this.joint.kind);
        this.output.textContent = text;
        if (this.range) this.slider.value = String(position);
        this.slider.setAttribute('aria-valuetext', text);

        const contact = this.currentContact();
        const pair = contact?.pairs?.[0];
        this.contact.hidden = !pair;
        if (pair) {
            const moving = this.labels.get(pair.moving) ?? pair.moving;
            const stationary = this.labels.get(pair.stationary) ?? pair.stationary;
            const additional = contact.pairs.length - 1;
            const message = 'Blocked by ' + moving + ' / ' + stationary;
            this.contact.textContent = additional ? message + ' (+' + additional + ')' : message;
        }
    }

    currentContact() {
        if (!this.range) return null;
        if (this.range.start_contact) return this.range.start_contact;

        const position = this.pose[this.joint.id];
        if (position === this.range.min && this.range.lower_contact) return this.range.lower_contact;
        if (position === this.range.max && this.range.upper_contact) return this.range.upper_contact;
        return null;
    }

    describeJoint(joint) {
        const part = this.labels.get(joint.item) ?? joint.item;
        const kind = joint.kind === 'revolute' ? 'Hinge' : 'Slide';
        return part + ' · ' + kind + ' (' + joint.id + ')';
    }

    moveTo(value) {
        if (!this.range || !Number.isFinite(value) || !this.joint) return;

        const { min, max, step } = this.range;
        let allowed = Math.max(min, Math.min(max, value));
        if (allowed !== min && allowed !== max) {
            const lattice = this.rangeStart + Math.round((allowed - this.rangeStart) / step) * step;
            allowed = Math.max(min, Math.min(max, Number(lattice.toPrecision(14))));
        }
        const id = this.joint.id;
        if (this.pose[id] === allowed) {
            this.updateReadout();
            return;
        }

        this.restorePose({ ...this.pose, [id]: allowed });
        this.updateReadout();
    }

    restorePose(pose) {
        this.pose = Object.fromEntries([...this.joints.values()].map(joint => {
            const value = pose[joint.id];
            return [joint.id, Number.isFinite(value) ? value : this.savedPose[joint.id]];
        }));
        const transforms = new Map();
        for (const joint of this.joints.values()) {
            const delta = this.pose[joint.id] - this.savedPose[joint.id];
            if (delta) transforms.set(joint.item, jointTransform(joint, delta));
        }
        this.model.setMotionPreview(transforms);
    }

    sliderKey(event) {
        if (!this.range || this.slider.disabled) return;

        const increments = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1, PageDown: -10, PageUp: 10 };
        if (event.key === 'Home' || event.key === 'End') {
            event.preventDefault();
            this.moveTo(event.key === 'Home' ? this.range.min : this.range.max);
        } else if (Object.hasOwn(increments, event.key)) {
            event.preventDefault();
            this.moveTo(this.pose[this.joint.id] + this.range.step * increments[event.key]);
        }
    }

    makeGuide(joint) {
        if (joint.kind === 'prismatic') return value => add(joint.origin_mm, scale(joint.axis, value));

        const bounds = this.model.savedPlacementBounds(joint.item);
        const towardPart = subtract(bounds?.center ?? joint.origin_mm, joint.origin_mm);
        const radial = subtract(towardPart, scale(joint.axis, dot(towardPart, joint.axis)));
        const reference = Math.abs(joint.axis[2]) < 0.8 ? [0, 0, 1] : [1, 0, 0];
        const length = Math.hypot(...radial);
        const direction = length > 1e-6 ? scale(radial, 1 / length) : normalize(cross(reference, joint.axis));
        const extent = this.model.bounds.extent;
        const radius = Math.max(extent * 0.13, Math.min(extent * 0.36, length));
        const start = add(joint.origin_mm, scale(direction, radius));
        const saved = this.savedPose[joint.id];
        return value => jointTransform(joint, value - saved)(start);
    }

    paint() {
        this.handle = null;
        this.sections = [];
        this.nodeLayer.hidden = !this.active;
        const projection = this.active ? this.model.overlayProjection() : null;
        if (projection) this.paintNodes(projection);
        if (!this.active || !this.guide) {
            this.overlay.replaceChildren();
            this.overlay.toggleAttribute('hidden', true);
            return;
        }

        const graphic = [];
        const canMove = Boolean(this.range && this.range.min !== this.range.max);
        if (canMove) {
            const { min, max, lower_contact, upper_contact } = this.range;
            this.sections = projectedSections(this.guide, projection, this.joint.kind, min, max);
            const path = screenPath(this.sections);
            if (path) graphic.push(svg('path', { class: 'interact-guide', d: path }));

            for (const [limit, contact] of [[min, lower_contact], [max, upper_contact]]) {
                if (!contact) continue;

                const stop = projection.project(this.guide(limit));
                if (onScreen(stop, projection.rect)) {
                    graphic.push(svg('circle', { class: 'interact-stop', cx: stop[0], cy: stop[1], r: 6 }));
                }
            }
        }

        const contact = this.currentContact();
        for (const pair of contact?.pairs ?? []) drawContact(graphic, pair.bounds_mm, projection);

        const point = projection.project(this.guide(this.pose[this.joint.id]));
        if (onScreen(point, projection.rect)) {
            const [cx, cy] = point;
            if (canMove) this.handle = { cx, cy, rect: projection.rect };
            const state = canMove ? 'ready' : this.request ? 'checking' : 'locked';
            graphic.push(svg('circle', { class: 'interact-handle', cx, cy, r: 5, 'data-motion-handle': '', 'data-state': state }));
        }
        this.overlay.replaceChildren(...graphic);
        this.overlay.toggleAttribute('hidden', !graphic.length);
    }

    paintNodes(projection) {
        for (const [id, node] of this.nodes) {
            const joint = this.joints.get(id);
            const anchor = joint.kind === 'prismatic' ? add(joint.origin_mm, scale(joint.axis, this.pose[id])) : joint.origin_mm;
            const point = projection.project(anchor);
            node.hidden = id === this.joint?.id || !onScreen(point, projection.rect);
            if (node.hidden) continue;

            const [x, y] = point;
            node.style.left = x + 'px';
            node.style.top = y + 'px';
        }
    }

    beginPointer(event) {
        if (!this.active || event.button !== 0 || event.shiftKey || this.drag || !this.isOverHandle(event)) return false;

        const { cx, cy, rect } = this.handle;
        this.drag = { id: event.pointerId, x: event.clientX - rect.left - cx, y: event.clientY - rect.top - cy };
        event.preventDefault();
        this.model.canvas.focus({ preventScroll: true });
        this.model.canvas.setPointerCapture(event.pointerId);
        return true;
    }

    movePointer(event) {
        const canvas = this.model.canvas;
        if (this.drag?.id !== event.pointerId) {
            canvas.toggleAttribute('data-motion-handle', this.active && this.isOverHandle(event));
            return false;
        }

        const rect = canvas.getBoundingClientRect();
        const x = event.clientX - rect.left - this.drag.x;
        const y = event.clientY - rect.top - this.drag.y;
        const value = closestPosition(this.sections, x, y, this.pose[this.joint.id], this.joint.kind);
        if (value !== null) this.moveTo(value);
        return true;
    }

    endPointer(event) {
        if (this.drag?.id !== event.pointerId) return false;

        this.cancelDrag();
        return true;
    }

    cancelDrag() {
        const canvas = this.model.canvas;
        const pointer = this.drag?.id;
        this.drag = null;
        if (pointer !== undefined && canvas.hasPointerCapture(pointer)) canvas.releasePointerCapture(pointer);
        canvas.toggleAttribute('data-motion-handle', false);
    }

    isOverHandle(event) {
        if (!this.handle) return false;

        const { cx, cy, rect } = this.handle;
        return Math.hypot(event.clientX - rect.left - cx, event.clientY - rect.top - cy) <= 13;
    }
}

function drawContact(graphic, bounds, projection) {
    const min = bounds?.min;
    const max = bounds?.max;
    if (!Array.isArray(min) || !Array.isArray(max) || min.length !== 3 || max.length !== 3) return;
    if (min.some((value, axis) => !Number.isFinite(value) || !Number.isFinite(max[axis]) || value > max[axis])) return;

    const corners = Array.from({ length: 8 }, (_, mask) => min.map((value, axis) => (mask & (1 << axis)) ? max[axis] : value));
    let path = '';
    let screenSize = 0;
    for (const [index, point] of corners.entries()) {
        for (const axis of [1, 2, 4]) {
            if (index & axis) continue;

            const edge = projection.projectSegment(point, corners[index | axis]);
            if (!edge) continue;

            path += 'M' + edge.from.join(',') + 'L' + edge.to.join(',');
            screenSize = Math.max(screenSize, Math.hypot(edge.from[0] - edge.to[0], edge.from[1] - edge.to[1]));
        }
    }
    if (path) graphic.push(svg('path', { class: 'interact-contact-bounds', d: path }));

    if (screenSize < 8) {
        const center = min.map((value, axis) => (value + max[axis]) / 2);
        const point = projection.project(center);
        if (onScreen(point, projection.rect)) {
            graphic.push(svg('circle', { class: 'interact-contact-location', cx: point[0], cy: point[1], r: 7 }));
        }
    }
}

function projectedSections(guide, projection, kind, min, max) {
    if (min === max) return [];

    const steps = kind === 'revolute' ? Math.max(1, Math.min(240, Math.ceil((max - min) / 3))) : 1;
    const sections = [];
    for (let index = 0; index < steps; index++) {
        const start = min + (max - min) * index / steps;
        const end = index + 1 === steps ? max : min + (max - min) * (index + 1) / steps;
        const pointA = guide(start);
        const pointB = guide(end);
        const segment = projection.projectSegment(pointA, pointB);
        if (!segment) continue;

        const { from, to, fromT, toT } = segment;
        const delta = subtract(pointB, pointA);
        const clippedA = projection.projectDetail(add(pointA, scale(delta, fromT)));
        const clippedB = projection.projectDetail(add(pointA, scale(delta, toT)));
        const first = fromT === 0 ? start : start + (end - start) * fromT;
        const last = toT === 1 ? end : start + (end - start) * toT;
        sections.push({ from, to, start: first, end: last, wA: clippedA?.w ?? 1, wB: clippedB?.w ?? 1 });
    }
    return sections;
}

function onScreen(point, rect) {
    return point && point[0] >= 0 && point[0] <= rect.width && point[1] >= 0 && point[1] <= rect.height;
}

function closestPosition(sections, x, y, current, kind) {
    let best = null;
    let nearest = Infinity;
    for (const { from, to, start, end, wA, wB } of sections) {
        const dx = to[0] - from[0];
        const dy = to[1] - from[1];
        const squared = dx * dx + dy * dy;
        if (squared < 1e-4) continue;

        const fraction = Math.max(0, Math.min(1, ((x - from[0]) * dx + (y - from[1]) * dy) / squared));
        const worldFraction = fraction * wA / ((1 - fraction) * wB + fraction * wA);
        let value = start + (end - start) * worldFraction;
        if (fraction === 0) value = start;
        if (fraction === 1) value = end;
        const screenDistance = Math.hypot(x - from[0] - fraction * dx, y - from[1] - fraction * dy);
        const continuity = kind === 'revolute' ? Math.abs(current - value) * 0.04 : 0;
        const score = screenDistance + continuity;
        if (score >= nearest) continue;

        nearest = score;
        best = value;
    }
    return best;
}

function screenPath(sections) {
    let path = '';
    let previous = null;
    for (const { from, to } of sections) {
        if (!previous || Math.hypot(previous[0] - from[0], previous[1] - from[1]) > 0.1) path += 'M' + from.join(',');
        path += 'L' + to.join(',');
        previous = to;
    }
    return path;
}

function jointTransform(joint, delta) {
    if (joint.kind === 'prismatic') {
        const offset = scale(joint.axis, delta);
        return point => add(point, offset);
    }

    const angle = delta * radians;
    const cosine = Math.cos(angle);
    const sine = Math.sin(angle);
    return point => {
        const relative = subtract(point, joint.origin_mm);
        const parallel = dot(joint.axis, relative) * (1 - cosine);
        const rotated = add(add(scale(relative, cosine), scale(cross(joint.axis, relative), sine)), scale(joint.axis, parallel));
        return add(joint.origin_mm, rotated);
    };
}

function formatPosition(position, kind) {
    return positionFormat.format(position) + (kind === 'revolute' ? '°' : ' mm');
}

function add(a, b) { return a.map((value, axis) => value + b[axis]); }
function subtract(a, b) { return a.map((value, axis) => value - b[axis]); }
function scale(vector, factor) { return vector.map(value => value * factor); }
function dot(a, b) { return a.reduce((sum, value, axis) => sum + value * b[axis], 0); }
function cross(a, b) { return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]; }
function normalize(vector) { return scale(vector, 1 / Math.hypot(...vector)); }

function svg(name, attributes) {
    const element = document.createElementNS(svgNamespace, name);
    for (const [attribute, value] of Object.entries(attributes)) element.setAttribute(attribute, value);
    return element;
}
