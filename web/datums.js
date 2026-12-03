const svgNamespace = 'http://www.w3.org/2000/svg';
const formatNumber = new Intl.NumberFormat('en', { maximumFractionDigits: 6 });
const vectorText = values => '(' + values.map(value => formatNumber.format(value)).join(', ') + ')';
const datumType = datum => datum.kind === 'point' ? 'Point' : 'Axis';

export class DatumInspector {
    constructor(getProjection, beforeOpen, getReviewUrl) {
        this.getProjection = getProjection;
        this.button = document.querySelector('#datums-open');
        this.panel = document.querySelector('#datums-popover');
        this.overlay = document.querySelector('#datum-overlay');
        this.search = document.querySelector('#datum-search');
        this.filter = document.querySelector('#datum-context');
        this.list = document.querySelector('#datum-list');
        this.details = document.querySelector('#datum-details');
        this.definition = document.querySelector('#datum-definition');
        this.definitionDetails = document.querySelector('#datum-definition-details');
        this.actions = document.querySelector('#datum-actions');
        this.copyField = document.querySelector('#datum-copy-field');
        this.copyStatus = document.querySelector('#datum-copy-status');
        this.beforeOpen = beforeOpen;
        this.getReviewUrl = getReviewUrl;
        this.open = false;
        this.selected = null;
        this.showAll = false;
        this.placement = null;
        this.data = {};
        this.placements = new Map();
        this.rows = new Map();
        this.visible = [];
        this.hits = [];
        this.hovered = null;

        this.button.addEventListener('click', () => {
            if (this.open) {
                this.close();
                return;
            }
            beforeOpen();
            this.panel.showPopover();
        });
        this.panel.addEventListener('beforetoggle', event => {
            this.open = event.newState === 'open';
            this.button.setAttribute('aria-expanded', String(this.open));
            if (this.open) {
                this.showAll = false;
                this.selected = null;
                this.definition.open = false;
                this.search.value = '';
                this.render();
            } else this.clearHover();
        });
        document.querySelector('#copy-datum-reference').addEventListener('click', () => this.copy(false));
        document.querySelector('#copy-datum-review').addEventListener('click', () => this.copy(true));
        this.search.addEventListener('input', () => this.render());
        this.filter.addEventListener('click', () => {
            this.showAll = !this.showAll;
            this.search.value = '';
            this.render();
        });
    }

    close() {
        if (this.open) this.panel.hidePopover();
    }

    openReference(name) {
        if (!this.data.datums || !Object.hasOwn(this.data.datums, name)) return false;

        if (!this.open) {
            this.beforeOpen();
            this.panel.showPopover();
        }
        this.showAll = true;
        this.search.value = '';
        this.selected = name;
        this.render();
        return true;
    }

    async copy(review) {
        const name = this.selected;
        if (!name) return;

        const url = this.getReviewUrl(name, this.placement);
        const session = url.searchParams.get('session');
        const value = review ? url.href : session + '#datum=' + encodeURIComponent(name);
        try {
            await navigator.clipboard.writeText(value);
            if (name !== this.selected || !this.open) return;
            this.copyField.hidden = true;
            this.copyStatus.textContent = review ? 'Review link copied.' : 'Datum reference copied.';
        } catch {
            if (name !== this.selected || !this.open) return;
            this.copyField.value = value;
            this.copyField.hidden = false;
            this.copyField.select();
            this.copyStatus.textContent = 'Copy the selected text.';
        }
    }

    hit(clientX, clientY) {
        if (!this.open) return null;

        const rect = this.overlay.getBoundingClientRect();
        const point = [clientX - rect.left, clientY - rect.top];
        let closest = null;
        let distance = 8;
        for (const { name, from, to } of this.hits) {
            const next = distanceToSegment(point, from, to);
            if (next >= distance) continue;
            closest = name;
            distance = next;
        }
        return closest;
    }

    move(clientX, clientY) {
        const name = this.hit(clientX, clientY);
        if (name === this.hovered) return;
        this.hovered = name;
        this.paint();
    }

    clearHover() {
        this.hovered = null;
        this.paint();
    }

    pick(clientX, clientY) {
        const name = this.hit(clientX, clientY);
        if (!name) return false;
        this.select(name);
        return true;
    }

    setData(data, placements = new Map()) {
        this.data = data;
        this.placements = placements;
        this.button.hidden = !Object.keys(data.datums ?? {}).length;
        if (this.button.hidden) {
            this.close();
            this.selected = null;
            this.search.value = '';
            this.showAll = false;
        }
    }

    setPlacement(id) {
        if (id !== this.placement) {
            this.showAll = false;
            this.selected = null;
            this.definition.open = false;
            this.search.value = '';
        }
        this.placement = id;
        if (this.open) this.render();
    }

    render() {
        this.hovered = null;
        const query = this.search.value.trim().toLowerCase();
        const item = this.placements.get(this.placement);
        const bound = new Set(Object.values(item?.datum_parameters ?? {}));
        if (item?.datum_axis) bound.add(item.datum_axis);
        if (item) {
            for (const [name, users] of Object.entries(this.data.datum_recipe_users ?? {})) {
                if (users.includes(item.id)) bound.add(name);
            }
        }

        this.filter.hidden = !bound.size;
        this.filter.setAttribute('aria-pressed', String(this.showAll));
        const scoped = bound.size > 0 && !this.showAll;
        this.visible = Object.entries(this.data.datums ?? {}).filter(([name, datum]) => {
            const matches = name.toLowerCase().includes(query) || datum.kind.includes(query);
            return matches && (!scoped || bound.has(name));
        });
        const current = this.visible.some(([name]) => name === this.selected);
        const preferred = this.visible.find(([name]) => name === item?.datum_axis);
        const nextSelection = current ? this.selected : scoped ? (preferred ?? this.visible[0])?.[0] ?? null : null;

        this.rows.clear();
        const rows = this.visible.map(([name, datum]) => {
            const row = document.createElement('li');
            const button = document.createElement('button');
            button.type = 'button';
            button.textContent = name;
            const kind = document.createElement('span');
            kind.textContent = datumType(datum);
            button.append(kind);
            button.addEventListener('click', () => this.select(this.selected === name ? null : name));
            this.rows.set(name, button);
            row.append(button);
            return row;
        });
        if (!rows.length) {
            const empty = document.createElement('li');
            empty.textContent = 'No matching datums';
            rows.push(empty);
        }
        this.list.replaceChildren(...rows);
        this.select(nextSelection);
    }

    select(name) {
        if (name !== this.selected) this.definition.open = false;
        this.selected = name;
        this.copyField.hidden = true;
        this.copyStatus.textContent = '';
        for (const [id, button] of this.rows) button.setAttribute('aria-pressed', String(id === name));
        this.showDetails();
        this.paint();
    }

    showDetails() {
        const name = this.selected;
        const saved = this.data.datums?.[name];
        this.details.hidden = !saved;
        this.definition.hidden = !saved;
        this.actions.hidden = !saved;
        if (!saved) return;

        const session = this.getReviewUrl(name, this.placement).searchParams.get('session');
        const rows = [['ID', name], ['Session', session], ['Type', datumType(saved)]];
        const sourceRows = [];
        const coordinate = saved.position_mm ?? saved.origin_mm;
        const label = saved.kind === 'point' ? 'Position' : 'Origin';
        const frame = this.context(name);
        const resolved = frame ? apply(frame, coordinate) : coordinate;
        rows.push([frame ? label + ' in view' : label, vectorText(resolved) + ' mm']);
        if (saved.kind === 'axis') rows.push(['Length', formatNumber.format(saved.length_mm) + ' mm']);
        if (frame) rows.push(['Placement', this.placement]);

        const definition = this.data.datum_definitions?.[name];
        if (frame) sourceRows.push([label + ' in definition', vectorText(coordinate) + ' mm']);
        if (saved.kind === 'point') {
            if (definition) sourceRows.push(['Construction', JSON.stringify(definition.position_mm)]);
        } else {
            if (definition) sourceRows.push(['From', definition.from], ['To', definition.to], ['Roll reference', definition.roll]);
            for (const [index, axis] of saved.basis.entries()) {
                sourceRows.push(['XYZ'[index] + ' direction', vectorText(axis)]);
                if (frame) sourceRows.push(['XYZ'[index] + ' in view', vectorText(rotate(frame, axis))]);
            }
        }

        const users = this.users(name);
        if (users.length) rows.push(['Used by', users.join(' · ')]);

        this.details.replaceChildren(...descriptionRows(rows));
        this.definitionDetails.replaceChildren(...descriptionRows(sourceRows));
        this.definition.hidden = !sourceRows.length;
    }

    users(name) {
        const users = new Set();
        for (const [id, item] of this.placements) {
            if (item.datum_axis === name) users.add(id + ' (frame)');
            for (const [parameter, axis] of Object.entries(item.datum_parameters ?? {})) {
                if (axis === name) users.add(id + ' (' + parameter + ')');
            }
        }
        for (const id of this.data.datum_recipe_users?.[name] ?? []) users.add(id || 'Current part');
        for (const [id, definition] of Object.entries(this.data.datum_definitions ?? {})) {
            if ([definition.from, definition.to, definition.roll, definition.position_mm?.datum_ref].includes(name)) {
                users.add(id + ' (datum)');
            }
        }
        return [...users];
    }

    context(name) {
        const item = this.placements.get(this.placement);
        if (!item) return null;
        if (item.datum_axis === name) return this.data.datum_contexts?.[item.id];
        if (this.data.datum_recipe_users?.[name]?.includes(item.id)) return item.transform;
        return null;
    }

    paint() {
        const projection = this.open && this.getProjection();
        this.hits = [];
        if (!projection) {
            this.overlay.setAttribute('hidden', '');
            return;
        }

        const graphics = [];
        for (const [name, datum] of this.visible) {
            const selected = name === this.selected;
            const hovered = name === this.hovered;
            const highlight = selected || hovered;
            const style = highlight ? 'datum-mark datum-selected' : 'datum-mark';
            const frame = this.context(name);
            const origin = datum.position_mm ?? datum.origin_mm;
            const map = point => frame ? apply(frame, point) : point;
            const where = projection.project(map(origin));
            const visible = where && where[0] >= 0 && where[0] <= projection.rect.width
                && where[1] >= 0 && where[1] <= projection.rect.height;
            if (visible) {
                this.hits.push({ name, from: where, to: where });
                graphics.push(svg('circle', style, { cx: where[0], cy: where[1], r: highlight ? 4 : 2.5 }));
                if (highlight) {
                    const label = svg('text', 'datum-text', { x: where[0] + 8, y: where[1] - 8 });
                    label.textContent = name + ' · ' + datumType(datum);
                    graphics.push(label);
                }
            }
            if (datum.kind === 'point') continue;

            const endpoint = (index, length) => map(origin.map((value, axis) => value + datum.basis[index][axis] * length));
            const start = map(origin);
            const span = projection.projectSegment(start, endpoint(0, datum.length_mm));
            if (span) {
                this.hits.push({ name, from: span.from, to: span.to });
                graphics.push(...arrow(span, style));
                if (highlight && !visible) {
                    const label = svg('text', 'datum-text', {
                        x: (span.from[0] + span.to[0]) / 2 + 8,
                        y: (span.from[1] + span.to[1]) / 2 - 8,
                    });
                    label.textContent = name + ' · ' + datumType(datum);
                    graphics.push(label);
                }
            }
            if (!selected) continue;

            const triadSize = Math.min(30, Math.max(3, datum.length_mm * 0.32));
            for (const [index, axis] of [[1, 'y'], [2, 'z']]) {
                const segment = projection.projectSegment(start, endpoint(index, triadSize));
                if (segment) graphics.push(...arrow(segment, 'datum-mark datum-selected datum-' + axis));
            }
        }
        this.overlay.replaceChildren(...graphics);
        this.overlay.toggleAttribute('hidden', !graphics.length);
    }
}

function distanceToSegment([x, y], [ax, ay], [bx, by]) {
    const dx = bx - ax;
    const dy = by - ay;
    const lengthSquared = dx * dx + dy * dy;
    const offset = lengthSquared ? ((x - ax) * dx + (y - ay) * dy) / lengthSquared : 0;
    const t = Math.max(0, Math.min(1, offset));
    return Math.hypot(x - ax - t * dx, y - ay - t * dy);
}

function descriptionRows(rows) {
    return rows.flatMap(([label, value]) => {
        const term = document.createElement('dt');
        const description = document.createElement('dd');
        term.textContent = label;
        description.textContent = value;
        return [term, description];
    });
}

function apply(frame, point) {
    const rotated = rotate(frame, point);
    return frame.translation_mm.map((value, axis) => value + rotated[axis]);
}

function rotate(frame, point) {
    return point.map((_, axis) => frame.axes.reduce(
        (sum, direction, index) => sum + direction[axis] * point[index], 0));
}

function arrow({ from, to, toClipped }, style) {
    const result = [svg('line', style, { x1: from[0], y1: from[1], x2: to[0], y2: to[1] })];
    const [dx, dy] = [to[0] - from[0], to[1] - from[1]];
    const length = Math.hypot(dx, dy);
    if (!toClipped && length >= 12) {
        const [ux, uy] = [dx / length, dy / length];
        const base = [to[0] - ux * 7, to[1] - uy * 7];
        result.push(svg('polyline', style, {
            points: [[base[0] - uy * 3, base[1] + ux * 3], to, [base[0] + uy * 3, base[1] - ux * 3]].join(' ')
        }));
    }
    return result;
}

function svg(tag, style, attributes) {
    const element = document.createElementNS(svgNamespace, tag);
    element.setAttribute('class', style);
    for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
    return element;
}
