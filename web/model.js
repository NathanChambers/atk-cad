import { meshMeasurementFeatures } from './measurement-geometry.js';

const vertexSource = `
    attribute vec3 position;
    attribute vec3 normal;
    attribute vec3 bodyColor;
    uniform vec3 right;
    uniform vec3 up;
    uniform vec3 eye;
    uniform vec3 target;
    uniform vec2 scale;
    uniform float perspective;
    varying vec3 surfaceNormal;
    varying vec3 surfaceColor;

    void main() {
        vec3 relative = position - target;
        vec2 screen = vec2(dot(relative, right), dot(relative, up)) * scale;
        if (perspective > 0.0) {
            float w = 1.0 - dot(relative, eye) * perspective;
            // Keep the near plane at a fixed distance from the eye as the target moves.
            gl_Position = vec4(screen, w - perspective, w);
        } else {
            // Pan changes framing while the clip range stays centered on the part.
            gl_Position = vec4(screen, -dot(position, eye) * 0.5, 1.0);
        }
        surfaceNormal = normal;
        surfaceColor = bodyColor;
    }
`;

const fragmentSource = `
    precision mediump float;
    varying vec3 surfaceNormal;
    varying vec3 surfaceColor;
    uniform bool edges;
    uniform vec4 edgeColor;

    void main() {
        vec3 color = edgeColor.rgb;
        if (!edges) {
            vec3 light = normalize(vec3(0.35, -0.55, 0.85));
            float intensity = 0.54 + 0.46 * max(dot(surfaceNormal, light), 0.0);
            color = surfaceColor * intensity;
        }
        gl_FragColor = vec4(color, edges ? edgeColor.a : 1.0);
    }
`;

const angles = {
    iso: [-Math.PI / 4, Math.atan(Math.SQRT1_2)],
    front: [-Math.PI / 2, 0],
    top: [-Math.PI / 2, Math.PI / 2],
    right: [0, 0],
};

const depthCellSize = 48;

export class ModelView {
    constructor(canvas, orbitChanged, itemPicked, viewChanged) {
        const gl = canvas.getContext('webgl', { alpha: true, antialias: true });
        if (!gl) throw new Error('WebGL is unavailable in this browser.');

        this.canvas = canvas;
        this.viewChanged = viewChanged;
        this.gl = gl;
        this.shader = linkProgram(gl);
        this.faceBuffer = gl.createBuffer();
        this.edgeBuffer = gl.createBuffer();
        this.faceCount = 0;
        this.edgeCount = 0;
        this.sectionEdgeCount = 0;
        this.ghostEdgeCount = 0;
        this.drag = null;
        this.zoom = 1;
        this.target = [0, 0, 0];
        this.perspective = false;
        this.items = [];
        this.motionPreview = false;
        this.measurement = null;
        this.interaction = null;
        this.hiddenItems = new Set();
        this.ghostRoots = [];
        this.section = null;
        this.parameterFaces = new Map();
        this.selectedItems = [];
        this.bounds = { center: [0, 0, 0], extent: 1 };
        this.depthIndex = null;
        [this.yaw, this.pitch] = angles.iso;

        this.position = gl.getAttribLocation(this.shader, 'position');
        this.normal = gl.getAttribLocation(this.shader, 'normal');
        this.bodyColor = gl.getAttribLocation(this.shader, 'bodyColor');
        const uniformNames = ['right', 'up', 'eye', 'target', 'scale', 'perspective', 'edges', 'edgeColor'];
        this.uniform = Object.fromEntries(uniformNames.map(name => [name, gl.getUniformLocation(this.shader, name)]));

        gl.useProgram(this.shader);
        gl.enable(gl.DEPTH_TEST);
        gl.enable(gl.CULL_FACE);
        gl.depthFunc(gl.LEQUAL);
        gl.clearColor(0, 0, 0, 0);

        this.resize = new ResizeObserver(() => this.draw());
        this.resize.observe(canvas);
        this.bindControls(orbitChanged, itemPicked);
    }

    setMesh(mesh, keepCamera = false) {
        this.setMeshes(mesh ? [{ id: null, mesh }] : [], keepCamera);
    }

    setMeshes(items, keepCamera, hidden = new Set(), selected = [], ghostRoots = []) {
        const target = this.target.map((value, axis) => this.bounds.center[axis] + value * this.bounds.extent);
        const available = items.filter(item => item.mesh);
        this.bounds = meshBounds(available);
        this.items = available.map(({ id, mesh }) => {
            const vertices = mesh.vertices.map(vertex => this.normalizedPoint(vertex));
            return { id, baseMesh: mesh, mesh, vertices };
        });

        this.motionPreview = false;
        this.target = keepCamera ? this.normalizedPoint(target) : [0, 0, 0];
        this.setPresentation(hidden, selected, ghostRoots);
    }

    setMotionPreview(transforms, exact = false) {
        if (!this.motionPreview && !transforms.size) return;

        this.motionPreview = transforms.size > 0;
        for (const item of this.items) {
            const root = item.id?.split('/', 1)[0];
            const transform = transforms.get(exact ? item.id : root);
            if (!transform && item.mesh === item.baseMesh) continue;

            const vertices = transform ? item.baseMesh.vertices.map(transform) : item.baseMesh.vertices;
            item.mesh = transform ? { ...item.baseMesh, vertices } : item.baseMesh;
            item.vertices = vertices.map(vertex => this.normalizedPoint(vertex));
        }
        this.uploadMeshes();
    }

    savedPlacementBounds(selection) {
        const placements = Array.isArray(selection) ? selection : [selection];
        const matches = this.items.filter(item => placements.some(id => matchesPlacement(item.id, id)));
        return matches.length ? meshBounds(matches.map(item => ({ mesh: item.baseMesh }))) : null;
    }

    focusRegion(selection) {
        const region = this.savedPlacementBounds(selection);
        if (!region) return;

        this.target = this.normalizedPoint(region.center);
        this.zoom = Math.max(0.2, Math.min(12, this.bounds.extent / region.extent));
        this.draw();
    }

    reviewCamera() {
        const target_mm = this.target.map((value, axis) => this.bounds.center[axis] + value * this.bounds.extent);
        const { yaw, pitch, perspective } = this;
        return { target_mm, yaw, pitch, scale_mm: this.bounds.extent / this.zoom, perspective };
    }

    reviewVisibility() {
        const { rect, projectDetail } = this.overlayProjection();
        const visible = this.items.filter(item => !this.hiddenItems.has(item.id));
        const inView = visible.filter(item => {
            const { min, max } = meshBounds([item]);
            const corners = [];
            for (const x of [min[0], max[0]]) {
                for (const y of [min[1], max[1]]) {
                    for (const z of [min[2], max[2]]) {
                        const point = projectDetail([x, y, z]);
                        if (point) corners.push(point);
                    }
                }
            }
            return corners.length > 0
                && corners.some(point => point.x >= 0)
                && corners.some(point => point.x <= rect.width)
                && corners.some(point => point.y >= 0)
                && corners.some(point => point.y <= rect.height);
        });
        return {
            visible_placements: visible.map(item => item.id).filter(Boolean),
            in_view_placements: inView.map(item => item.id).filter(Boolean),
        };
    }

    restoreReviewCamera(camera) {
        this.target = this.normalizedPoint(camera.target_mm);
        this.yaw = camera.yaw;
        this.pitch = camera.pitch;
        this.zoom = Math.max(0.2, Math.min(12, this.bounds.extent / camera.scale_mm));
        this.perspective = camera.perspective;
        this.draw();
    }

    setPresentation(hidden, selected, ghostRoots = []) {
        this.hiddenItems = new Set(hidden);
        this.selectedItems = selected;
        this.ghostRoots = ghostRoots;
        this.uploadMeshes();
    }

    setSection(section) {
        this.section = section;
        this.uploadMeshes();
    }

    isGhosted(id) {
        return this.ghostRoots.length > 0 && !this.ghostRoots.some(root => matchesPlacement(id, root));
    }

    isSectionVisible(point) {
        const section = this.section;
        return !section || dot(point, section.normal) <= dot(section.origin, section.normal) + 1e-6;
    }

    setParameterFaces(faces) {
        if (faces.size === this.parameterFaces.size && [...faces].every(([id, indices]) => {
            const current = this.parameterFaces.get(id);
            return current?.size === indices.size && [...indices].every(index => current.has(index));
        })) return false;

        this.parameterFaces = faces;
        this.uploadMeshes();
        return true;
    }

    uploadMeshes() {
        const faces = [];
        const edges = [];
        const cutEdges = [];
        const ghostEdges = [];
        const normal = this.section?.normal;
        const offset = normal ? dot(this.normalizedPoint(this.section.origin), normal) : 0;
        for (const item of this.items) {
            const { id, mesh, vertices } = item;
            item.sectionTriangles = null;
            if (this.hiddenItems.has(id)) continue;

            const ghosted = this.isGhosted(id);
            const distances = normal ? vertices.map(vertex => dot(vertex, normal) - offset) : null;
            const edgeTarget = ghosted ? ghostEdges : edges;
            for (const [first, second] of mesh.edges) {
                const a = vertices[first];
                const b = vertices[second];
                if (!distances) {
                    edgeTarget.push(...a, ...b);
                    continue;
                }
                const da = distances[first];
                const db = distances[second];
                if (da <= 0 && db <= 0) edgeTarget.push(...a, ...b);
                else if (da <= 0) edgeTarget.push(...a, ...sectionCrossing(a, b, da, db));
                else if (db <= 0) edgeTarget.push(...sectionCrossing(a, b, da, db), ...b);
            }
            if (ghosted) continue;

            if (distances) item.sectionTriangles = [];
            const primaryCount = mesh.primary_triangles ?? mesh.triangles.length;
            const primaryColor = primaryCount < mesh.triangles.length ? [0.34, 0.72, 0.59] : [0.45, 0.75, 0.88];
            const componentColor = [0.76, 0.79, 0.83];
            const selectedColor = [0.99, 0.73, 0.39];
            const parameterColor = [0.77, 0.55, 1];
            const isSelected = this.selectedItems.some(selected => matchesPlacement(id, selected));
            const parameterFaces = this.parameterFaces.get(id);
            for (const [index, triangle] of mesh.triangles.entries()) {
                const [a, b, c] = triangle.map(index => vertices[index]);
                const surfaceNormal = triangleNormal(a, b, c);
                const bodyColor = index < primaryCount ? primaryColor : componentColor;
                let color = isSelected ? selectedColor : bodyColor;
                if (parameterFaces?.has(index)) color = color.map((channel, axis) => channel * 0.62 + parameterColor[axis] * 0.38);
                const polygon = distances ? sectionPolygon(triangle, vertices, distances, cutEdges) : [a, b, c];
                for (let corner = 2; corner < polygon.length; corner += 1) {
                    const face = [polygon[0], polygon[corner - 1], polygon[corner]];
                    item.sectionTriangles?.push(face);
                    for (const vertex of face) faces.push(...vertex, ...surfaceNormal, ...color);
                }
            }
        }

        const gl = this.gl;
        gl.bindBuffer(gl.ARRAY_BUFFER, this.faceBuffer);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(faces), gl.STATIC_DRAW);
        gl.bindBuffer(gl.ARRAY_BUFFER, this.edgeBuffer);
        const combinedEdges = new Float32Array(edges.length + cutEdges.length + ghostEdges.length);
        combinedEdges.set(edges);
        combinedEdges.set(cutEdges, edges.length);
        combinedEdges.set(ghostEdges, edges.length + cutEdges.length);
        gl.bufferData(gl.ARRAY_BUFFER, combinedEdges, gl.STATIC_DRAW);

        this.faceCount = faces.length / 9;
        this.edgeCount = edges.length / 3;
        this.sectionEdgeCount = cutEdges.length / 3;
        this.ghostEdgeCount = ghostEdges.length / 3;
        this.draw();
    }

    normalizedPoint(point) {
        const { center, extent } = this.bounds;
        return point.map((value, axis) => (value - center[axis]) / extent);
    }

    measurementFeatures(placement = null, transform = null) {
        if (this.hiddenItems.has(placement)) return [];

        const item = this.items.find(item => item.id === placement);
        return item ? meshMeasurementFeatures(item.mesh, transform) : [];
    }

    overlayProjection() {
        const { rect, projectLocal, projectLocalSegment, perspective } = this.viewportProjection();
        const projectDetail = point => {
            const detail = projectLocal(this.normalizedPoint(point));
            if (detail && !this.isSectionVisible(point)) detail.sectionHidden = true;
            return detail;
        };
        const project = point => {
            const detail = projectDetail(point);
            return detail && !detail.sectionHidden ? [detail.x, detail.y] : null;
        };
        const projectSegment = (from, to) => {
            const section = this.section;
            if (!section) return projectLocalSegment(this.normalizedPoint(from), this.normalizedPoint(to));

            const offset = dot(section.origin, section.normal);
            const first = dot(from, section.normal) - offset;
            const second = dot(to, section.normal) - offset;
            if (first > 0 && second > 0) return null;

            let start = 0;
            let end = 1;
            if (first > 0) {
                start = first / (first - second);
                from = sectionCrossing(from, to, first, second);
            } else if (second > 0) {
                end = first / (first - second);
                to = sectionCrossing(from, to, first, second);
            }
            const segment = projectLocalSegment(this.normalizedPoint(from), this.normalizedPoint(to));
            if (!segment) return null;

            return {
                ...segment,
                fromT: start + (end - start) * segment.fromT,
                toT: start + (end - start) * segment.toT,
                fromClipped: start > 0 || segment.fromClipped,
                toClipped: end < 1 || segment.toClipped,
            };
        };
        const { extent } = this.bounds;
        const isVisible = (detail, toleranceMm = 0.01) => {
            if (!detail || detail.sectionHidden || !insideViewport(detail.x, detail.y, rect)) return false;

            const nearest = this.surfaceAt(detail.x, detail.y, rect, projectLocal);
            if (!nearest) return true;

            // Compare in camera space so the tolerance is independent of perspective magnification.
            const tolerance = Math.min(toleranceMm / extent, 0.001);
            const distance = perspective ? (1 / detail.depth - 1 / nearest.depth) / perspective : nearest.depth - detail.depth;
            return distance <= tolerance;
        };
        return { rect, extent, project, projectDetail, projectSegment, isVisible };
    }

    viewportProjection() {
        const rect = this.canvas.getBoundingClientRect();
        const { right, up, eye } = this.cameraAxes();
        const perspective = this.perspectiveStrength();
        const target = this.target;
        const halfExtent = this.viewExtent(Math.min(rect.width, rect.height)) / 2;
        const halfWidth = rect.width / 2;
        const halfHeight = rect.height / 2;
        const clipPosition = local => {
            const relative = local.map((value, axis) => value - target[axis]);
            const forward = dot(relative, eye);
            const w = 1 - forward * perspective;
            const x = dot(relative, right) * halfExtent;
            const y = -dot(relative, up) * halfExtent;
            const z = perspective ? w - perspective : -dot(local, eye) * 0.5;
            return { x, y, z, w, forward };
        };
        const screenPoint = ({ x, y, w }) => [halfWidth + x / w, halfHeight + y / w];
        const projectLocal = local => {
            const position = clipPosition(local);
            const { w, forward } = position;
            if (perspective && w < perspective / 2) return null;

            const [x, y] = screenPoint(position);
            // Reciprocal clip W, like device depth, interpolates linearly in screen space.
            return { x, y, w, depth: perspective ? 1 / w : forward };
        };
        const projectLocalSegment = (from, to) => {
            if (halfWidth <= 0 || halfHeight <= 0) return null;

            const first = clipPosition(from);
            const last = clipPosition(to);
            const range = clipSegmentRange(first, last, halfWidth, halfHeight);
            if (!range) return null;

            const [fromT, toT] = range;
            const screenAt = factor => {
                const projected = screenPoint(interpolateClipPosition(first, last, factor));
                return projected.map((value, axis) => Math.max(0, Math.min(axis ? rect.height : rect.width, value)));
            };
            return { from: screenAt(fromT), to: screenAt(toT), fromClipped: fromT > 0, toClipped: toT < 1, fromT, toT };
        };
        return { rect, projectLocal, projectLocalSegment, perspective };
    }

    framePart(id) {
        const matches = this.items.filter(item => matchesPlacement(item.id, id));
        if (!matches.length) return;

        const { center } = meshBounds(matches);
        this.target = this.normalizedPoint(center);
        this.draw();
    }

    setView(view) {
        this.perspective = view === 'perspective';
        if (!this.perspective) [this.yaw, this.pitch] = angles[view];
        this.draw();
    }

    fit() {
        this.zoom = 1;
        this.target = [0, 0, 0];
        this.draw();
    }

    bindControls(orbitChanged, itemPicked) {
        const canvas = this.canvas;
        canvas.addEventListener('contextmenu', event => event.preventDefault());
        canvas.addEventListener('pointerdown', event => {
            if (event.button < 0 || event.button > 2 || this.drag || this.faceCount === 0) return;
            if (this.interaction?.beginPointer(event) || this.interaction?.drag) return;
            event.preventDefault();
            canvas.focus({ preventScroll: true });
            canvas.setPointerCapture(event.pointerId);
            this.drag = { id: event.pointerId, x: event.clientX, y: event.clientY, moved: false };
        });
        canvas.addEventListener('pointermove', event => {
            if (!this.drag) {
                if (this.interaction?.active && this.interaction.movePointer(event)) return;
                this.datumInspector?.move(event.clientX, event.clientY);
                this.measurement?.move(event.clientX, event.clientY);
                return;
            }
            if (this.drag.id !== event.pointerId) return;
            const dx = event.clientX - this.drag.x;
            const dy = event.clientY - this.drag.y;
            if (dx === 0 && dy === 0) return;
            if (!this.drag.moved && event.buttons === 1 && !event.shiftKey && Math.hypot(dx, dy) < 3) return;

            if (!this.drag.moved) this.datumInspector?.clearHover();
            this.drag = { id: event.pointerId, x: event.clientX, y: event.clientY, moved: true };
            if ((event.buttons & 6) !== 0 || event.shiftKey) {
                this.pan(dx, dy);
                return;
            }

            this.orbit(-dx * 0.008, dy * 0.008);
            orbitChanged();
        });
        canvas.addEventListener('pointerup', event => {
            if (this.interaction?.endPointer(event)) return;
            if (this.interaction?.active) return;
            if (this.drag?.id !== event.pointerId || this.drag.moved || event.button !== 0 || event.shiftKey) return;
            if (this.measurement?.pick(event.clientX, event.clientY, event.ctrlKey || event.metaKey)) return;
            if (this.datumInspector?.pick(event.clientX, event.clientY)) return;
            if (this.items.some(item => item.id !== null)) {
                itemPicked(this.pickItem(event.clientX, event.clientY), event.ctrlKey || event.metaKey);
            }
        });
        canvas.addEventListener('pointerleave', () => {
            this.datumInspector?.clearHover();
            this.measurement?.clearHover();
            canvas.removeAttribute('data-motion-handle');
        });
        canvas.addEventListener('lostpointercapture', event => {
            this.interaction?.endPointer(event);
            if (this.drag?.id === event.pointerId) this.drag = null;
        });
        canvas.addEventListener('wheel', event => {
            if (this.faceCount === 0 || event.ctrlKey) return;
            event.preventDefault();
            const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 320 : 1;
            this.zoomBy(Math.exp(-event.deltaY * unit * 0.0016));
        }, { passive: false });
        canvas.addEventListener('keydown', event => {
            if (this.faceCount === 0) return;
            const keys = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
            if (Object.hasOwn(keys, event.key)) {
                event.preventDefault();
                const [x, y] = keys[event.key];
                if (event.shiftKey) {
                    this.pan(x * 24, y * 24);
                    return;
                }

                this.orbit(-x * 0.12, y * 0.12);
                orbitChanged();
            } else if (['+', '=', '-'].includes(event.key)) {
                event.preventDefault();
                this.zoomBy(event.key === '-' ? 1 / 1.18 : 1.18);
            }
        });
    }

    orbit(yaw, pitch) {
        this.yaw += yaw;
        this.pitch = Math.max(-Math.PI / 2, Math.min(Math.PI / 2, this.pitch + pitch));
        this.draw();
    }

    zoomBy(factor) {
        this.zoom = Math.max(0.2, Math.min(12, this.zoom * factor));
        this.draw();
    }

    pan(dx, dy) {
        const { clientWidth, clientHeight } = this.canvas;
        const pixels = Math.max(1, Math.min(clientWidth, clientHeight));
        const unitsPerPixel = 2 / this.viewExtent(pixels);
        const { right, up } = this.cameraAxes();
        this.target = this.target.map((value, axis) => value + (up[axis] * dy - right[axis] * dx) * unitsPerPixel);
        this.draw();
    }

    viewExtent(pixels) {
        return pixels * 0.98 * this.zoom;
    }

    perspectiveStrength() {
        return this.perspective ? 1 / (3 + Math.hypot(...this.target)) : 0;
    }

    cameraAxes() {
        const yawSin = Math.sin(this.yaw);
        const yawCos = Math.cos(this.yaw);
        const pitchSin = Math.sin(this.pitch);
        const pitchCos = Math.cos(this.pitch);
        return {
            right: [-yawSin, yawCos, 0],
            up: [-pitchSin * yawCos, -pitchSin * yawSin, pitchCos],
            eye: [pitchCos * yawCos, pitchCos * yawSin, pitchSin],
        };
    }

    pickItem(clientX, clientY) {
        const { rect, projectLocal } = this.viewportProjection();
        const hit = this.surfaceAt(clientX - rect.left, clientY - rect.top, rect, projectLocal);
        return hit?.id ?? null;
    }

    surfaceAt(x, y, rect, projectLocal) {
        if (!insideViewport(x, y, rect)) return null;

        if (this.depthIndex?.width !== rect.width || this.depthIndex?.height !== rect.height) {
            this.depthIndex = this.indexDepth(rect, projectLocal);
        }

        const { rows, columns, cells } = this.depthIndex;
        const column = Math.min(columns - 1, Math.floor(x / depthCellSize));
        const row = Math.min(rows - 1, Math.floor(y / depthCellSize));
        const candidates = cells.get(row * columns + column);
        if (!candidates) return null;

        let hit = null;
        let nearest = -Infinity;
        for (const { id, a, b, c } of candidates) {
            const depth = triangleDepth(x, y, a, b, c);
            if (depth > nearest) {
                nearest = depth;
                hit = { id, depth };
            }
        }
        return hit;
    }

    indexDepth(rect, projectLocal) {
        const columns = Math.ceil(rect.width / depthCellSize);
        const rows = Math.ceil(rect.height / depthCellSize);
        const cells = new Map();
        for (const { id, mesh, vertices, sectionTriangles } of this.items) {
            if (this.hiddenItems.has(id) || this.isGhosted(id)) continue;

            const projected = sectionTriangles ? null : vertices.map(projectLocal);
            const triangles = sectionTriangles ?? mesh.triangles;
            for (const triangle of triangles) {
                let [a, b, c] = sectionTriangles ? triangle.map(projectLocal) : triangle.map(index => projected[index]);
                if (!a || !b || !c) continue;

                const area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
                if (area >= 0) {
                    if (!sectionTriangles || area === 0) continue;
                    [b, c] = [c, b];
                }

                const left = Math.max(0, Math.floor(Math.min(a.x, b.x, c.x) / depthCellSize));
                const right = Math.min(columns - 1, Math.floor(Math.max(a.x, b.x, c.x) / depthCellSize));
                const top = Math.max(0, Math.floor(Math.min(a.y, b.y, c.y) / depthCellSize));
                const bottom = Math.min(rows - 1, Math.floor(Math.max(a.y, b.y, c.y) / depthCellSize));
                const candidate = { id, a, b, c };
                for (let row = top; row <= bottom; row += 1) {
                    for (let column = left; column <= right; column += 1) {
                        const key = row * columns + column;
                        if (!cells.has(key)) cells.set(key, []);
                        cells.get(key).push(candidate);
                    }
                }
            }
        }
        return { width: rect.width, height: rect.height, rows, columns, cells };
    }

    draw() {
        this.depthIndex = null;
        const { canvas, gl, uniform } = this;
        const ratio = Math.min(window.devicePixelRatio || 1, 2);
        const width = Math.max(1, Math.round(canvas.clientWidth * ratio));
        const height = Math.max(1, Math.round(canvas.clientHeight * ratio));
        if (canvas.width !== width || canvas.height !== height) {
            canvas.width = width;
            canvas.height = height;
        }

        gl.viewport(0, 0, width, height);
        gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
        this.measurement?.cameraChanged();
        this.viewChanged?.();
        if (!this.faceCount && !this.edgeCount && !this.sectionEdgeCount && !this.ghostEdgeCount) return;

        const extent = this.viewExtent(Math.min(width, height));
        const { right, up, eye } = this.cameraAxes();
        gl.uniform3fv(uniform.right, right);
        gl.uniform3fv(uniform.up, up);
        gl.uniform3fv(uniform.eye, eye);
        gl.uniform3fv(uniform.target, this.target);
        gl.uniform2f(uniform.scale, extent / width, extent / height);
        gl.uniform1f(uniform.perspective, this.perspectiveStrength());

        gl.enable(gl.POLYGON_OFFSET_FILL);
        gl.polygonOffset(1, 1);
        gl.bindBuffer(gl.ARRAY_BUFFER, this.faceBuffer);
        gl.enableVertexAttribArray(this.position);
        gl.enableVertexAttribArray(this.normal);
        gl.enableVertexAttribArray(this.bodyColor);
        gl.vertexAttribPointer(this.position, 3, gl.FLOAT, false, 36, 0);
        gl.vertexAttribPointer(this.normal, 3, gl.FLOAT, false, 36, 12);
        gl.vertexAttribPointer(this.bodyColor, 3, gl.FLOAT, false, 36, 24);
        gl.uniform1i(uniform.edges, 0);
        if (this.section) gl.disable(gl.CULL_FACE);
        gl.drawArrays(gl.TRIANGLES, 0, this.faceCount);
        if (this.section) gl.enable(gl.CULL_FACE);
        gl.disable(gl.POLYGON_OFFSET_FILL);

        gl.bindBuffer(gl.ARRAY_BUFFER, this.edgeBuffer);
        gl.vertexAttribPointer(this.position, 3, gl.FLOAT, false, 0, 0);
        gl.disableVertexAttribArray(this.normal);
        gl.disableVertexAttribArray(this.bodyColor);
        gl.uniform1i(uniform.edges, 1);
        gl.uniform4f(uniform.edgeColor, 0.10, 0.21, 0.29, 1);
        gl.drawArrays(gl.LINES, 0, this.edgeCount);
        gl.uniform4f(uniform.edgeColor, 0.96, 0.74, 0.37, 1);
        gl.drawArrays(gl.LINES, this.edgeCount, this.sectionEdgeCount);
        if (this.ghostEdgeCount) {
            gl.enable(gl.BLEND);
            gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
            gl.depthMask(false);
            gl.uniform4f(uniform.edgeColor, 0.55, 0.68, 0.78, 0.25);
            gl.drawArrays(gl.LINES, this.edgeCount + this.sectionEdgeCount, this.ghostEdgeCount);
            gl.depthMask(true);
            gl.disable(gl.BLEND);
        }
    }
}

function matchesPlacement(id, selection) {
    return id !== null && selection !== null && (id === selection || id.startsWith(selection + '/'));
}

function sectionCrossing(a, b, da, db) {
    const fraction = da / (da - db);
    return a.map((value, axis) => value + (b[axis] - value) * fraction);
}

function sectionPolygon(triangle, vertices, distances, edges) {
    const polygon = [];
    const crossings = [];
    let first = triangle[triangle.length - 1];
    for (const second of triangle) {
        const inside = distances[second] <= 0;
        if (inside !== (distances[first] <= 0)) {
            const crossing = sectionCrossing(vertices[first], vertices[second], distances[first], distances[second]);
            polygon.push(crossing);
            crossings.push(crossing);
        }
        if (inside) polygon.push(vertices[second]);
        first = second;
    }
    if (crossings.length === 2) edges.push(...crossings[0], ...crossings[1]);
    return polygon;
}

function meshBounds(items) {
    if (!items.length) return { center: [0, 0, 0], extent: 1 };

    const minimum = [Infinity, Infinity, Infinity];
    const maximum = [-Infinity, -Infinity, -Infinity];
    for (const { mesh } of items) {
        for (const vertex of mesh.vertices) {
            for (let axis = 0; axis < 3; axis += 1) {
                minimum[axis] = Math.min(minimum[axis], vertex[axis]);
                maximum[axis] = Math.max(maximum[axis], vertex[axis]);
            }
        }
    }

    const center = minimum.map((value, axis) => (value + maximum[axis]) / 2);
    const extent = Math.max(...maximum.map((value, axis) => value - minimum[axis]));
    return { center, extent: extent || 1, min: minimum, max: maximum };
}

function insideViewport(x, y, rect) {
    return x >= 0 && y >= 0 && x < rect.width && y < rect.height;
}

function clipSegmentRange(first, last, halfWidth, halfHeight) {
    // Clip homogeneous coordinates before dividing by W, matching the shader's six clip planes.
    const distances = ({ x, y, z, w }) => [halfWidth * w + x, halfWidth * w - x, halfHeight * w + y, halfHeight * w - y, w + z, w - z];
    const from = distances(first);
    const to = distances(last);
    let start = 0;
    let end = 1;
    for (let plane = 0; plane < from.length; plane += 1) {
        const a = from[plane];
        const b = to[plane];
        if (a < 0 && b < 0) return null;

        if (a < 0) start = Math.max(start, a / (a - b));
        else if (b < 0) end = Math.min(end, a / (a - b));
        if (start >= end) return null;
    }
    return [start, end];
}

function interpolateClipPosition(first, last, factor) {
    if (factor === 0) return first;
    if (factor === 1) return last;

    const at = axis => first[axis] + (last[axis] - first[axis]) * factor;
    return { x: at('x'), y: at('y'), w: at('w') };
}

function triangleDepth(x, y, a, b, c) {
    const bx = b.x - a.x;
    const by = b.y - a.y;
    const cx = c.x - a.x;
    const cy = c.y - a.y;
    const area = bx * cy - by * cx;
    if (area >= -1e-15) return -Infinity;

    const offsetX = x - a.x;
    const offsetY = y - a.y;
    const u = (offsetX * cy - offsetY * cx) / area;
    const v = (bx * offsetY - by * offsetX) / area;
    if (u < -1e-9 || v < -1e-9 || u + v > 1 + 1e-9) return -Infinity;

    return a.depth + u * (b.depth - a.depth) + v * (c.depth - a.depth);
}

function dot(a, b) {
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}

function triangleNormal(a, b, c) {
    const [x, y, z] = b.map((value, axis) => value - a[axis]);
    const [u, v, w] = c.map((value, axis) => value - a[axis]);
    const normal = [y * w - z * v, z * u - x * w, x * v - y * u];
    const length = Math.hypot(...normal) || 1;
    return normal.map(value => value / length);
}

function linkProgram(gl) {
    const program = gl.createProgram();
    for (const [type, source] of [[gl.VERTEX_SHADER, vertexSource], [gl.FRAGMENT_SHADER, fragmentSource]]) {
        const shader = gl.createShader(type);
        gl.shaderSource(shader, source);
        gl.compileShader(shader);
        if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(shader));
        gl.attachShader(program, shader);
        gl.deleteShader(shader);
    }

    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program));
    return program;
}
