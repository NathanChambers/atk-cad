const limit = 8 * 1024 * 1024;
const dot = (a, b) => a.reduce((sum, value, index) => sum + value * b[index], 0);
const vector = value => Array.isArray(value) && value.length === 3 && value.every(Number.isFinite);
const record = value => value && typeof value === 'object' && !Array.isArray(value);

function rigid(transform) {
    const { axes, translation_mm } = transform ?? {};
    if (!vector(translation_mm) || translation_mm.some(value => Math.abs(value) > 100000)) return false;
    if (!Array.isArray(axes) || axes.length !== 3 || !axes.every(vector)) return false;
    const [a, b, c] = axes;
    const cross = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    return axes.every(axis => Math.abs(dot(axis, axis) - 1) < 1e-6)
        && Math.abs(dot(a, b)) < 1e-6 && Math.abs(dot(b, c)) < 1e-6
        && Math.abs(dot(a, c)) < 1e-6 && Math.abs(dot(cross, c) - 1) < 1e-6;
}

export function validateResult(result, target) {
    if (result?.schema_version !== 1 || result.session !== target.session || result.revision !== target.revision) {
        throw new Error('Analysis results must match this assembly and its current revision.');
    }
    if (!Array.isArray(result.frames) || !result.frames.length || result.frames.length > 2000) {
        throw new Error('Analysis results need between 1 and 2,000 frames.');
    }
    for (const frame of result.frames) {
        if (typeof frame?.label !== 'string' || !frame.label.trim() || frame.label.length > 120 || !record(frame.placements)) {
            throw new Error('Every frame needs a label and a placement map.');
        }
        for (const [id, transform] of Object.entries(frame.placements)) {
            if (!target.parts.has(id) || !rigid(transform)) throw new Error('Invalid placement transform for ' + id + '.');
        }
        if (frame.metrics !== undefined && (!record(frame.metrics) || Object.entries(frame.metrics).some(([name, value]) => !name.trim() || name.length > 120 || !Number.isFinite(value)))) {
            throw new Error('Frame metrics must be named finite numbers.');
        }
    }
    return result.frames;
}

function move(before, after) {
    return point => {
        const offset = point.map((value, i) => value - before.translation_mm[i]);
        const local = before.axes.map(axis => dot(axis, offset));
        return after.translation_mm.map((value, i) => value + after.axes.reduce((sum, axis, j) => sum + axis[i] * local[j], 0));
    };
}

export class AnalysisPreview {
    constructor(model, beforePreview, afterPreview) {
        this.model = model;
        this.beforePreview = beforePreview;
        this.afterPreview = afterPreview;
        this.panel = document.querySelector('#analysis-preview');
        this.input = document.querySelector('#analysis-file');
        this.snapshot = document.querySelector('#analysis-input');
        this.slider = document.querySelector('#analysis-frame');
        this.status = document.querySelector('#analysis-status');
        this.reset = document.querySelector('#analysis-reset');
        this.target = null;
        this.request = null;
        this.frames = [];
        this.active = false;
        this.input.addEventListener('change', () => this.load());
        this.slider.addEventListener('input', () => this.showFrame());
        this.reset.addEventListener('click', () => this.clear());
    }

    setTarget(session, revision, items = []) {
        this.clear();
        const parts = new Map(items.filter(item => item.mesh && rigid(item.transform)).map(item => [item.id, item.transform]));
        this.target = session && revision && parts.size ? { session, revision, parts } : null;
        this.panel.hidden = !this.target;
        if (this.target) this.snapshot.href = '/api/analysis-input?' + new URLSearchParams({ session });
    }

    async load() {
        const file = this.input.files[0];
        const target = this.target;
        this.input.value = '';
        if (!file || !target) return;
        const request = {};
        this.request = request;
        try {
            if (file.size > limit) throw new Error('Analysis results exceed the 8 MiB file limit.');
            const data = JSON.parse(await file.text());
            if (this.target !== target || this.request !== request) return;
            this.frames = validateResult(data, target);
            this.beforePreview();
            this.active = true;
            this.slider.value = '0';
            this.slider.max = String(this.frames.length - 1);
            this.slider.disabled = this.frames.length === 1;
            this.reset.disabled = false;
            this.showFrame();
        } catch (error) {
            if (this.target !== target || this.request !== request) return;
            this.clear();
            this.status.textContent = error.message;
        }
    }

    showFrame() {
        const frame = this.frames[Number(this.slider.value)];
        const transforms = Object.entries(frame.placements)
            .map(([id, transform]) => [id, move(this.target.parts.get(id), transform)]);
        this.model.setMotionPreview(new Map(transforms), true);
        this.slider.setAttribute('aria-valuetext', frame.label);
        const metrics = Object.entries(frame.metrics ?? {}).map(([name, value]) => name + ' ' + value);
        this.status.textContent = [frame.label, ...metrics].join(' · ');
        this.afterPreview();
    }

    clear() {
        this.request = null;
        const wasActive = this.active;
        this.active = false;
        this.frames = [];
        this.slider.disabled = true;
        this.reset.disabled = true;
        this.status.textContent = '';
        if (wasActive) {
            this.model.setMotionPreview(new Map());
            this.afterPreview();
        }
    }
}
