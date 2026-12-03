const svgNamespace = 'http://www.w3.org/2000/svg';
const select = id => document.getElementById('kinematics-' + id);
const precision = { minimumSignificantDigits: 3, maximumSignificantDigits: 3, signDisplay: 'negative' };
const decimal = new Intl.NumberFormat(undefined, precision);
const scientific = new Intl.NumberFormat(undefined, { ...precision, notation: 'scientific' });
const formatNumber = value => {
    const magnitude = Math.abs(value);
    const formatter = magnitude !== 0 && (magnitude < 0.001 || magnitude >= 10000) ? scientific : decimal;
    return formatter.format(value);
};
const empty = new Map();
const plot = { left: 60, right: 345, top: 13, bottom: 97 };
const blend = (a, b, fraction) => a + (b - a) * fraction;
const dot = (a, b) => a.reduce((sum, value, index) => sum + value * b[index], 0);

function rotationQuaternion(axes) {
    const [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = axes;
    const squares = [1 + xx - yy - zz, 1 - xx + yy - zz, 1 - xx - yy + zz, 1 + xx + yy + zz];
    const largest = squares.indexOf(Math.max(...squares));
    const rows = [
        [squares[0], xy + yx, xz + zx, yz - zy],
        [xy + yx, squares[1], yz + zy, zx - xz],
        [xz + zx, yz + zy, squares[2], xy - yx],
        [yz - zy, zx - xz, xy - yx, squares[3]],
    ];
    return rows[largest].map(value => value / (2 * Math.sqrt(squares[largest])));
}

function interpolatePose(from, to, fraction) {
    const a = rotationQuaternion(from.axes);
    const b = rotationQuaternion(to.axes);
    const cosine = dot(a, b);
    const sign = cosine < 0 ? -1 : 1;
    // Normalized quaternion interpolation keeps the preview rigid.
    const rotation = a.map((value, index) => blend(value, sign * b[index], fraction));
    const length = Math.hypot(...rotation);
    const [x, y, z, w] = rotation.map(value => value / length);
    return {
        axes: [
            [1 - 2 * (y*y + z*z), 2 * (x*y + w*z), 2 * (x*z - w*y)],
            [2 * (x*y - w*z), 1 - 2 * (x*x + z*z), 2 * (y*z + w*x)],
            [2 * (x*z + w*y), 2 * (y*z - w*x), 1 - 2 * (x*x + y*y)],
        ],
        translation_mm: from.translation_mm.map((value, index) => blend(value, to.translation_mm[index], fraction)),
    };
}

function svg(tag, attributes) {
    const element = document.createElementNS(svgNamespace, tag);
    for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
    return element;
}

function moveFromSaved(saved, solved) {
    return vertex => {
        const offset = vertex.map((value, index) => value - saved.translation_mm[index]);
        const local = saved.axes.map(axis => axis.reduce((sum, value, index) => sum + value * offset[index], 0));
        return solved.translation_mm.map((value, index) =>
            solved.axes.reduce((coordinate, axis, component) => coordinate + axis[index] * local[component], value));
    };
}

export class KinematicsReview {
    constructor(model, prepare) {
        this.model = model;
        this.prepare = prepare;
        this.panel = select('panel');
        this.open = select('open');
        this.runSelect = select('run');
        this.status = select('status');
        this.results = select('results');
        this.play = select('play');
        this.slider = select('sample');
        this.pose = select('pose');
        this.metrics = select('metrics');
        this.metric = select('metric');
        this.chart = select('chart');
        this.table = select('table').tBodies[0];
        this.overlay = select('overlay');
        this.base = new Map();
        this.open.addEventListener('click', () => this.panel.hidden ? this.show() : this.close());
        select('close').addEventListener('click', () => this.close(true));
        this.panel.addEventListener('keydown', event => {
            const popoverOpen = select('data').matches(':popover-open') || select('provenance').matches(':popover-open');
            if (event.key === 'Escape' && !popoverOpen) this.close(true);
        });
        this.runSelect.addEventListener('change', () => void this.load(this.runSelect.value));
        this.slider.addEventListener('input', () => this.jump(Number(this.slider.value)));
        this.pose.addEventListener('change', () => {
            if (this.pose.value !== '') this.jump(Number(this.pose.value));
        });
        this.metric.addEventListener('change', () => this.drawMetrics());
        this.play.addEventListener('click', () => this.togglePlayback());
        const trail = select('trail');
        trail.addEventListener('click', () => {
            const enabled = trail.getAttribute('aria-pressed') !== 'true';
            trail.setAttribute('aria-pressed', String(enabled));
            trail.title = enabled ? 'Hide point paths' : 'Show point paths';
            this.paint();
        });
        this.chart.addEventListener('pointerdown', event => {
            if (!event.isPrimary || event.button !== 0 || !this.result) return;
            event.preventDefault();
            this.chart.setPointerCapture(event.pointerId);
            this.seekChart(event.clientX);
        });
        this.chart.addEventListener('pointermove', event => {
            if (this.chart.hasPointerCapture(event.pointerId)) this.seekChart(event.clientX);
        });
        select('data').addEventListener('toggle', event => {
            if (event.newState === 'open') this.revealRow(this.table.rows[this.index]);
        });
    }

    seekChart(clientX) {
        const rect = this.chart.getBoundingClientRect();
        const normalized = ((clientX - rect.left) * 360 / rect.width - plot.left) / (plot.right - plot.left);
        const index = Math.round(normalized * (this.result.bundle.samples.length - 1));
        if (index !== this.index || this.timer != null) this.jump(index);
    }

    setSource(session, revision, items) {
        const changed = this.session !== session;
        if (changed) {
            this.close();
            this.result = null;
        }
        this.session = session;
        this.revision = revision;
        this.base = new Map(items.map(item => [item.id, item.transform]));
        this.open.hidden = !session;
        if (this.panel.hidden || !this.result) return;
        if (!this.current()) this.stop();
        this.present();
    }

    async request(params) {
        const response = await fetch('/api/kinematics?' + new URLSearchParams(params), { cache: 'no-store' });
        const reply = await response.json();
        if (!response.ok || !reply.ok) throw new Error(reply.error || 'Unable to read kinematics.');
        return reply.result;
    }

    async show() {
        this.prepare();
        this.panel.hidden = false;
        this.open.setAttribute('aria-expanded', 'true');
        select('close').focus();
        this.results.hidden = true;
        this.runSelect.replaceChildren();
        this.status.textContent = 'Loading runs…';
        this.status.hidden = false;
        const session = this.session;
        const token = this.token = {};
        try {
            const { runs } = await this.request({ session });
            if (this.token !== token) return;
            this.runSelect.replaceChildren(...runs.map(run => {
                const suffix = run.status === 'current' ? '' : run.status === 'stale' ? ' (stale)' : ' (source unavailable)';
                const duplicate = runs.some(other => other.id !== run.id && other.case.label === run.case.label);
                return new Option(run.case.label + (duplicate ? ' · ' + run.id : '') + suffix, run.id);
            }));
            this.runSelect.disabled = !runs.length;
            if (!runs.length) {
                this.status.textContent = 'No saved kinematics runs.';
                return;
            }
            const previous = this.result?.id;
            const preferred = runs.find(run => run.id === previous) ?? runs.find(run => run.status === 'current') ?? runs[0];
            this.runSelect.value = preferred.id;
            await this.load(preferred.id);
        } catch (error) {
            if (this.token === token) this.status.textContent = error.message;
        }
    }

    async load(id) {
        this.stop();
        this.clearPreview();
        this.closePopovers();
        this.result = null;
        this.results.hidden = true;
        this.status.textContent = 'Loading run…';
        this.status.hidden = false;
        const token = this.token = {};
        try {
            const result = await this.request({ session: this.session, id });
            if (this.token !== token) return;
            this.result = result;
            this.index = 0;
            const { bundle } = result;
            this.slider.max = bundle.samples.length - 1;
            this.pose.replaceChildren(new Option('Named pose', ''), ...bundle.samples.flatMap((sample, index) =>
                sample.label ? [new Option(sample.label, index)] : []));
            this.pose.disabled = this.pose.options.length < 2;
            const definitions = Object.entries(bundle.metrics);
            this.metric.replaceChildren(...definitions.map(([key, value]) => new Option(value.label, key)));
            this.metrics.hidden = !definitions.length;
            const { source, solver, case: runCase } = bundle;
            const details = [
                ['Solver', solver.name + ' ' + solver.version],
                ['Source', source.session + ' · ' + source.revision],
                ...(runCase.notes ? [['Notes', runCase.notes]] : []),
                ...Object.values(runCase.assumptions ?? {}).map(item => [item.label, formatNumber(item.value) + ' ' + item.unit]),
            ];
            select('provenance').querySelector('dl').replaceChildren(...details.flatMap(([label, value]) => {
                const term = document.createElement('dt');
                term.textContent = label;
                const description = document.createElement('dd');
                description.textContent = value;
                return [term, description];
            }));
            this.results.hidden = false;
            this.drawMetrics();
        } catch (error) {
            if (this.token === token) this.status.textContent = error.message;
        }
    }

    current() {
        return this.result?.status === 'current' && this.result.bundle.source.revision === this.revision;
    }

    close(restoreFocus = false) {
        this.token = null;
        this.stop();
        this.panel.hidden = true;
        this.open.setAttribute('aria-expanded', 'false');
        this.closePopovers();
        this.clearPreview();
        if (restoreFocus) this.open.focus();
    }

    closePopovers() {
        for (const id of ['data', 'provenance']) {
            const popover = select(id);
            if (popover.matches(':popover-open')) popover.hidePopover();
        }
    }

    clearPreview() {
        this.activeSample = null;
        this.overlay.setAttribute('hidden', '');
        this.overlay.replaceChildren();
        if (this.preview) this.model()?.setMotionPreview(empty, true);
        this.preview = false;
    }

    jump(index, fromPlayback = false) {
        if (!this.result || !Number.isInteger(index)) return;
        if (!fromPlayback) this.stop();
        this.index = Math.max(0, Math.min(index, this.result.bundle.samples.length - 1));
        this.present();
    }

    present() {
        const { bundle, status } = this.result;
        const sample = bundle.samples[this.index];
        const current = this.current();
        this.status.hidden = current;
        this.status.textContent = current ? '' : status === 'source_unavailable'
            ? 'Source unavailable. Geometry playback disabled.' : 'Stale run. Geometry playback disabled.';
        this.slider.value = this.index;
        this.pose.value = sample.label ? String(this.index) : '';
        this.play.disabled = !current || bundle.samples.length < 2;
        this.slider.setAttribute('aria-valuetext', this.sampleLabel(sample, this.index));
        const selected = this.metric.value;
        const metric = sample.metrics?.[selected];
        select('value').textContent = metric == null ? '—' : formatNumber(metric) + ' ' + bundle.metrics[selected].unit;
        const diagnostic = select('diagnostic');
        diagnostic.hidden = sample.status !== 'failed';
        diagnostic.textContent = diagnostic.hidden ? '' : 'Failed: ' + sample.diagnostic;
        const oldRow = this.table.querySelector('[aria-current]');
        oldRow?.removeAttribute('aria-current');
        const row = this.table.rows[this.index];
        row?.setAttribute('aria-current', 'true');
        this.revealRow(row);
        if (this.chartMarker) {
            const x = this.sampleX(this.index, bundle.samples.length);
            this.chartMarker.setAttribute('x1', x);
            this.chartMarker.setAttribute('x2', x);
        }
        if (!current || sample.status !== 'solved') {
            this.clearPreview();
            return;
        }
        this.activeSample = sample;
        this.preview = true;
        this.previewPose(sample.placements ?? {});
    }

    previewPose(placements) {
        const transforms = new Map();
        for (const [id, pose] of Object.entries(placements)) {
            const saved = this.base.get(id);
            if (saved) transforms.set(id, moveFromSaved(saved, pose));
        }
        this.model()?.setMotionPreview(transforms, true);
        this.paint();
    }

    sampleLabel(sample, index) {
        const { sweep } = this.result.bundle;
        const input = formatNumber(sample.value) + ' ' + sweep.unit;
        return (sample.label ?? 'Sample ' + (index + 1)) + ' · ' + sweep.label + ' ' + input;
    }

    drawMetrics() {
        const { samples, metrics } = this.result.bundle;
        const chosen = this.metric.value;
        const values = samples.map(sample => sample.metrics?.[chosen] ?? null);
        const available = values.filter(value => value !== null);
        const range = select('range');
        select('table-metric').textContent = metrics[chosen]?.label ?? 'Result';
        this.chart.replaceChildren();
        this.chartMarker = null;
        if (available.length) {
            const min = Math.min(...available);
            const max = Math.max(...available);
            range.replaceChildren(...[['Min', min], ['Max', max]].map(([label, value]) => {
                const item = document.createElement('span');
                const caption = document.createElement('small');
                caption.textContent = label;
                const reading = document.createElement('strong');
                reading.textContent = formatNumber(value) + ' ' + metrics[chosen].unit;
                item.append(caption, reading);
                return item;
            }));
            const y = value => max === min ? (plot.top + plot.bottom) / 2
                : plot.bottom - (plot.bottom - plot.top) * (value - min) / (max - min);
            const ticks = max === min ? [min] : [min, min / 2 + max / 2, max];
            for (const value of ticks) {
                const height = y(value);
                this.chart.append(svg('line', { x1: plot.left, x2: plot.right, y1: height, y2: height, class: 'kinematics-grid' }));
                this.chartLabel(plot.left - 5, height + 3, formatNumber(value), 'end');
            }
            const indices = new Set([0, Math.floor((samples.length - 1) / 2), samples.length - 1]);
            for (const index of indices) {
                this.chartLabel(this.sampleX(index, samples.length), 113, formatNumber(samples[index].value), index === 0 ? 'start' : index === samples.length - 1 ? 'end' : 'middle');
            }
            this.chartLabel(plot.right, 125, this.result.bundle.sweep.unit, 'end');
            let path = '';
            values.forEach((value, index) => {
                const x = this.sampleX(index, samples.length);
                if (samples[index].status === 'failed') {
                    this.chart.append(svg('line', { x1: x, x2: x, y1: plot.top, y2: plot.bottom, class: 'kinematics-gap' }));
                }
                if (value === null) return;
                path += (index && values[index - 1] !== null ? 'L' : 'M') + x + ' ' + y(value) + ' ';
                this.chart.append(svg('circle', { cx: x, cy: y(value), r: 2 }));
            });
            this.chart.prepend(svg('path', { d: path }));
            this.chartMarker = svg('line', { y1: plot.top, y2: plot.bottom, class: 'kinematics-marker' });
            this.chart.append(this.chartMarker);
        } else {
            range.textContent = 'No measured samples.';
        }
        this.table.replaceChildren(...samples.map((sample, index) => {
            const row = document.createElement('tr');
            const button = document.createElement('button');
            button.type = 'button';
            button.textContent = sample.label ?? String(index + 1);
            button.addEventListener('click', () => this.jump(index));
            row.insertCell().append(button);
            row.insertCell().textContent = formatNumber(sample.value) + ' ' + this.result.bundle.sweep.unit;
            const value = values[index];
            row.insertCell().textContent = sample.status === 'failed' ? 'Failed' : value === null ? '—' : formatNumber(value) + ' ' + metrics[chosen].unit;
            return row;
        }));
        this.present();
    }

    sampleX(index, count) {
        return count === 1 ? (plot.left + plot.right) / 2 : plot.left + (plot.right - plot.left) * index / (count - 1);
    }

    chartLabel(x, y, value, anchor) {
        const label = svg('text', { x, y, 'text-anchor': anchor });
        label.textContent = value;
        this.chart.append(label);
    }

    revealRow(row) {
        const viewport = this.table.closest('.kinematics-table-scroll');
        if (!row || viewport.scrollHeight <= viewport.clientHeight) return;
        const bounds = viewport.getBoundingClientRect();
        const target = row.getBoundingClientRect();
        if (target.top < bounds.top) viewport.scrollTop += target.top - bounds.top;
        if (target.bottom > bounds.bottom) viewport.scrollTop += target.bottom - bounds.bottom;
    }

    togglePlayback() {
        if (this.timer != null) {
            this.stop();
            this.present();
            return;
        }
        if (!this.current()) return;
        const { samples } = this.result.bundle;
        const last = samples.length - 1;
        if (this.index === last) this.jump(0, true);
        this.setPlayState(true);
        let start = performance.now();
        let previous = start;
        const tick = now => {
            if (!this.current()) {
                this.stop();
                this.clearPreview();
                return;
            }
            const fraction = (now - start) * Number(select('speed').value) / 350;
            if (fraction >= 1) {
                this.jump(this.index + 1, true);
                start = now;
                if (this.index === last || samples[this.index].status === 'failed') {
                    this.stop();
                    return;
                }
            } else if (now - previous >= 30 && fraction > 0) {
                this.previewBetween(samples[this.index], samples[this.index + 1], fraction);
                previous = now;
            }
            this.timer = requestAnimationFrame(tick);
        };
        this.timer = requestAnimationFrame(tick);
    }

    previewBetween(from, to, fraction) {
        if (from.status !== 'solved' || to.status !== 'solved') return;
        const first = from.placements ?? {};
        const second = to.placements ?? {};
        const ids = new Set([...Object.keys(first), ...Object.keys(second)]);
        const poses = Object.create(null);
        for (const id of ids) {
            const a = Object.hasOwn(first, id) ? first[id] : this.base.get(id);
            const b = Object.hasOwn(second, id) ? second[id] : this.base.get(id);
            if (a && b) poses[id] = interpolatePose(a, b, fraction);
        }
        this.previewPose(poses);
    }

    stop() {
        cancelAnimationFrame(this.timer);
        this.timer = null;
        this.setPlayState(false);
    }

    setPlayState(playing) {
        this.play.classList.toggle('playing', playing);
        const label = playing ? 'Pause' : 'Play';
        this.play.setAttribute('aria-label', label);
        this.play.title = label;
    }

    paint() {
        const overlays = this.activeSample?.overlays;
        const projection = overlays && this.model()?.overlayProjection();
        this.overlay.toggleAttribute('hidden', !projection);
        if (!projection) return;
        const nodes = [];
        if (select('trail').getAttribute('aria-pressed') === 'true') this.paintPointPaths(projection, nodes);
        for (const [id, overlay] of Object.entries(overlays)) {
            const origin = overlay.position_mm ?? overlay.origin_mm;
            const point = projection.project(origin);
            if (overlay.direction) {
                const tips = [-1, 1].map(sign => origin.map((value, axis) => value + sign * projection.extent * 0.12 * overlay.direction[axis]));
                const segment = projection.projectSegment(...tips);
                if (segment) {
                    nodes.push(svg('line', { x1: segment.from[0], y1: segment.from[1], x2: segment.to[0], y2: segment.to[1] }));
                }
            }
            if (!point) continue;
            nodes.push(svg('circle', { cx: point[0], cy: point[1], r: 4 }));
            const label = svg('text', { x: point[0] + 7, y: point[1] - 7 });
            label.textContent = this.result.bundle.overlays[id].label;
            nodes.push(label);
        }
        this.overlay.replaceChildren(...nodes);
        this.overlay.toggleAttribute('hidden', !nodes.length);
    }

    paintPointPaths(projection, nodes) {
        const { overlays, samples } = this.result.bundle;
        for (const [id, definition] of Object.entries(overlays)) {
            if (definition.kind !== 'point') continue;
            let path = '';
            for (let index = 1; index < samples.length; index += 1) {
                const a = samples[index - 1].overlays?.[id]?.position_mm;
                const b = samples[index].overlays?.[id]?.position_mm;
                if (!a || !b) continue;
                const segment = projection.projectSegment(a, b);
                if (segment) path += 'M' + segment.from.join(' ') + ' L' + segment.to.join(' ') + ' ';
            }
            if (path) nodes.push(svg('path', { d: path, class: 'kinematics-trail' }));
        }
    }
}
