import { ModelView } from './model.js';
import { AnalysisPreview } from './analysis.js';
import { AssemblyInteraction } from './interact.js';
import { annotationDepthToleranceMm, dimensionGraphics, MeasurementOverlay, valueLabel } from './measure.js';
import { ProjectBrowser } from './project-browser.js';

const workspacePath = document.querySelector('#workspace-path');
const workspaceOpen = document.querySelector('#workspace-open');
const workspacePicker = document.querySelector('#workspace-picker');
const partInfo = document.querySelector('#part-info');
const status = document.querySelector('#status');
const views = [...document.querySelectorAll('[data-view]')];
const fit = document.querySelector('#fit');
const drawingOpen = document.querySelector('#drawing-open');
const drawingPopover = document.querySelector('#drawing-popover');
const drawingTitle = document.querySelector('#drawing-title');
const sheet = document.querySelector('#sheet');
const parametersOpen = document.querySelector('#parameters-open');
const parametersPopover = document.querySelector('#parameters-popover');
const parameterDimensionOverlay = document.querySelector('#parameter-dimension-overlay');
const parameterRows = document.querySelector('#parameter-rows');
const parameterHighlightStatus = document.querySelector('#parameter-highlight-status');
const parameterShowAll = document.querySelector('#parameter-show-all');
const parameterButtons = new Map();
const parameterOperators = { '+': '+', '-': '−', '*': '×', '/': '÷' };
const canvas = document.querySelector('#model');
const assemblyToggle = document.querySelector('#assembly-toggle');
const assemblyPanel = document.querySelector('#assembly-panel');
const assemblyList = document.querySelector('#assembly-items');
const displayGroupsPanel = document.querySelector('#display-groups');
const displayGroupList = document.querySelector('#display-group-list');
const displayGroupForm = document.querySelector('#display-group-form');
const displayGroupName = document.querySelector('#display-group-name');
const saveDisplayGroup = document.querySelector('#save-display-group');
const showAllParts = document.querySelector('#show-all-parts');
const framePart = document.querySelector('#frame-part');
const partOrigin = document.querySelector('#part-origin');
const openSourcePart = document.querySelector('#open-source-part');

let workspaces = [];
const initialLocation = new URL(location.href);
let selected = initialLocation.searchParams.get('session');
let pendingPlacement = initialLocation.searchParams.get('item');
let shown = null;
let loaded = null;
let loadedStamp = null;
let loadedModel = null;
let loadedParameters = null;
let parameterOverlayOpen = false;
let selectedParameter = null;
let standaloneDependencies = [];
let standaloneParameterGeometry = [];
let parameterDimensions = [];
let drawingSvg = null;
let sheetUrl = null;
let pending = null;
let model = null;
let measurement = null;
let interaction = null;
let modelError = null;
let viewRevision = 0;
let isAssembly = false;
let analysis = null;
let assemblyItems = [];
let assemblyRows = new Map();
const hiddenItems = new Set();
let visibilityKey = null;
let displayGroups = [];
let displayGroupButtons = [];
const expandedItems = new Set();
let selectedItem = null;
const projectBrowser = new ProjectBrowser(workspacePicker, selectWorkspace);

try {
    model = new ModelView(canvas, () => markView(model.perspective ? 'perspective' : null), selectItem, () => {
        paintParameterDimensions();
        if (interaction?.active) interaction.paint();
    });
    measurement = new MeasurementOverlay(model);
    model.measurement = measurement;
    interaction = new AssemblyInteraction(model, active => {
        if (active) {
            analysis?.clear();
            closeParameters();
        }
        applyAssemblyPresentation();
    });
    analysis = new AnalysisPreview(model, () => {
        interaction.close();
        closeParameters();
    }, updateMeasurement);
    model.interaction = interaction;
} catch (error) {
    modelError = error.message;
}

canvas.addEventListener('webglcontextlost', event => {
    event.preventDefault();
    modelError = 'The 3D context was lost. Reload the viewer to reconnect.';
    interaction?.setTarget(null);
    enableCamera(false);
    paintParameterDimensions();
    updateMeasurement();
    updateAssemblyControls();
    showStatus(modelError);
});

workspaceOpen.addEventListener('click', openWorkspacePicker);
document.addEventListener('keydown', event => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'p') {
        event.preventDefault();
        openWorkspacePicker();
    }
    if (event.key !== 'Escape') return;

    if (interaction?.active) {
        event.preventDefault();
        interaction.close();
        return;
    }
    if (parameterOverlayOpen) {
        event.preventDefault();
        closeParameters();
        return;
    }
    if (measurement?.active && !workspacePicker.open && !drawingPopover.matches(':popover-open')) {
        measurement.clear();
    }
});

for (const button of views) {
    button.addEventListener('click', () => setView(button.dataset.view));
}
fit.addEventListener('click', () => model.fit());
assemblyToggle.addEventListener('click', () => showAssemblyPanel(assemblyPanel.hidden));
showAllParts.addEventListener('click', () => {
    hiddenItems.clear();
    saveAssemblyVisibility();
    applyAssemblyPresentation();
});
displayGroupForm.addEventListener('submit', event => {
    event.preventDefault();
    const name = displayGroupName.value.trim();
    if (!name || !hiddenItems.size) return;

    const existing = displayGroups.find(group => group.name.toLowerCase() === name.toLowerCase());
    if (existing) {
        displayGroupName.setCustomValidity('Choose a different display group name.');
        displayGroupName.reportValidity();
        return;
    }

    displayGroups.push({ name, members: [...hiddenItems] });
    displayGroupName.value = '';
    saveAssemblyVisibility();
    renderDisplayGroups();
    updateDisplayGroups();
});
displayGroupName.addEventListener('input', () => displayGroupName.setCustomValidity(''));
framePart.addEventListener('click', () => {
    if (!modelError) model.framePart(selectedItem);
});
drawingPopover.addEventListener('beforetoggle', event => {
    if (event.newState === 'open') closeParameters();
    setSheet(event.newState === 'open' ? drawingSvg : null);
});
parametersOpen.addEventListener('click', () => {
    if (parameterOverlayOpen) {
        closeParameters();
        return;
    }
    interaction?.close();
    if (drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();
    parametersPopover.showPopover();
});
parametersPopover.addEventListener('beforetoggle', event => {
    parameterOverlayOpen = event.newState === 'open';
    selectedParameter = null;
    parametersOpen.setAttribute('aria-expanded', String(parameterOverlayOpen));
    updateParameterOverlay();
});
parameterShowAll.addEventListener('click', () => selectParameter(null));
for (const button of document.querySelectorAll('#measure-mode-inspect, #measure-mode-distance')) {
    button.addEventListener('click', closeParameters);
}

function openWorkspacePicker() {
    if (drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();
    closeParameters();
    interaction?.close();
    void projectBrowser.open(selected);
}

function selectWorkspace(id, item = null) {
    workspacePicker.close();
    const url = new URL(location.href);
    url.searchParams.set('session', id);
    if (item) url.searchParams.set('item', item);
    else url.searchParams.delete('item');
    history.replaceState(null, '', url);

    pendingPlacement = item;
    if (selected === id && shown === id) {
        if (item) focusPlacement(item);
        pendingPlacement = null;
        return;
    }

    selected = id;
    updateWorkspaceLabel();
    clearPart('Loading saved part…');
    void refresh();
}

function focusPlacement(id) {
    const placement = assemblyRows.get(id);
    if (!placement) return;

    const alreadySelected = selectedItem === id;
    let revealed = false;
    for (const partId of placement.partIds) {
        if (hiddenItems.delete(partId)) revealed = true;
    }
    showAssemblyPanel(true);
    selectItem(id);
    if (revealed) {
        saveAssemblyVisibility();
        if (alreadySelected) applyAssemblyPresentation();
    }
    if (!modelError) model?.framePart(id);
}

function updateWorkspaces(ids, initial) {
    workspaces = ids;
    if (!workspaces.includes(selected)) selected = workspaces.includes(initial) ? initial : (workspaces[0] ?? null);
    updateWorkspaceLabel();
}

function updateWorkspaceLabel() {
    workspacePath.textContent = selected ?? 'No workspace selected';
    workspacePath.title = selected ?? '';
}

function showAssemblyPanel(open) {
    assemblyPanel.hidden = !open;
    assemblyToggle.setAttribute('aria-expanded', String(open));
}

function setAssemblyItems(items, changedWorkspace, tree, projectKey) {
    isAssembly = Boolean(items);
    assemblyItems = items ?? [];
    const ids = new Set(assemblyItems.map(item => item.id));
    const key = items && projectKey ? 'atk-cad:visibility:' + projectKey + ':' + shown : null;
    if (changedWorkspace) {
        expandedItems.clear();
        selectedItem = null;
    }
    if (visibilityKey !== key || changedWorkspace) {
        restoreAssemblyVisibility(key);
        renderDisplayGroups();
    }
    for (const id of hiddenItems) {
        if (!ids.has(id)) hiddenItems.delete(id);
    }

    assemblyToggle.hidden = !items;
    if (!items || changedWorkspace) showAssemblyPanel(Boolean(items));

    const active = document.activeElement;
    const focusedId = active?.closest('[data-assembly-id]')?.dataset.assemblyId;
    const before = assemblyRows.get(focusedId);
    const focusedControl = ['disclosure', 'visibility', 'label'].find(name => before?.[name] === active);
    assemblyRows = new Map();
    const rootItems = tree ?? assemblyItems;
    assemblyList.replaceChildren(...rootItems.map(item => createAssemblyRow(item, 0)));
    if (!assemblyRows.has(selectedItem)) selectedItem = null;
    for (const id of expandedItems) {
        if (!assemblyRows.get(id)?.disclosure) expandedItems.delete(id);
    }

    updateAssemblyControls();
    const focused = assemblyRows.get(focusedId)?.[focusedControl];
    focused?.focus({ preventScroll: true });
}

function createAssemblyRow(item, depth) {
    const row = document.createElement('li');
    row.dataset.assemblyId = item.id;
    row.style.setProperty('--assembly-indent', Math.min(depth, 6) * 12 + 'px');
    const label = document.createElement('button');
    label.type = 'button';
    label.className = 'assembly-label';
    label.textContent = item.label;
    label.addEventListener('click', () => selectItem(item.id));

    const partIds = assemblyItems.filter(part => part.mesh && (part.id === item.id || part.id.startsWith(item.id + '/'))).map(part => part.id);
    const visibility = document.createElement('button');
    visibility.type = 'button';
    visibility.className = 'icon-control';
    visibility.disabled = !partIds.length;
    const visibilityIcon = document.createElement('img');
    visibilityIcon.width = 20;
    visibilityIcon.height = 20;
    visibilityIcon.alt = '';
    visibilityIcon.draggable = false;
    visibility.append(visibilityIcon);
    visibility.addEventListener('click', () => {
        if (partIds.every(id => hiddenItems.has(id))) {
            for (const id of partIds) hiddenItems.delete(id);
        } else {
            for (const id of partIds) hiddenItems.add(id);
        }
        saveAssemblyVisibility();
        applyAssemblyPresentation();
    });

    let disclosure = null;
    let children = null;
    if (item.children) {
        disclosure = document.createElement('button');
        disclosure.type = 'button';
        disclosure.className = 'icon-control assembly-disclosure';
        disclosure.addEventListener('click', () => {
            if (!expandedItems.delete(item.id)) expandedItems.add(item.id);
            updateAssemblyControls();
        });
        children = document.createElement('ul');
        children.id = 'assembly-children-' + item.id;
        children.className = 'assembly-children';
        disclosure.setAttribute('aria-controls', children.id);
        children.replaceChildren(...item.children.map(child => createAssemblyRow(child, depth + 1)));
        row.append(disclosure);
    }

    row.append(label, visibility);
    if (children) row.append(children);
    if (item.error) {
        const notice = document.createElement('span');
        notice.className = 'assembly-error';
        notice.textContent = item.error;
        row.append(notice);
    }

    assemblyRows.set(item.id, { item, label, visibility, visibilityIcon, partIds, disclosure, children });
    return row;
}

function selectItem(id) {
    if (interaction?.active) return;
    if (id !== null && !assemblyRows.has(id)) return;
    if (id !== null) {
        for (let separator = id.lastIndexOf('/'); separator !== -1; separator = id.lastIndexOf('/', separator - 1)) {
            expandedItems.add(id.slice(0, separator));
        }
    }
    if (selectedItem === id) {
        updateAssemblyControls();
        return;
    }

    selectedItem = id;
    applyAssemblyPresentation();
}

function applyAssemblyPresentation() {
    if (!modelError) model?.setPresentation(hiddenItems, interaction?.active ? null : selectedItem);
    updateParameterOverlay();
    updateAssemblyControls();
    updateMeasurement();
}

function restoreAssemblyVisibility(key) {
    visibilityKey = key;
    hiddenItems.clear();
    displayGroups = [];
    displayGroupName.value = '';
    displayGroupName.setCustomValidity('');
    if (!key) return;

    try {
        const saved = JSON.parse(localStorage.getItem(key));
        if (Array.isArray(saved?.hidden)) {
            for (const id of saved.hidden) {
                if (typeof id === 'string') hiddenItems.add(id);
            }
        }
        if (Array.isArray(saved?.groups)) {
            displayGroups = saved.groups.filter(group => typeof group?.name === 'string'
                && Array.isArray(group.members) && group.members.every(id => typeof id === 'string'));
        }
    } catch {
        // The viewer also works when storage is unavailable or invalid.
    }
}

function saveAssemblyVisibility() {
    if (!visibilityKey) return;

    try {
        localStorage.setItem(visibilityKey, JSON.stringify({ hidden: [...hiddenItems], groups: displayGroups }));
    } catch {
        // Preserve the current view if browser storage is unavailable.
    }
}

function renderDisplayGroups() {
    displayGroupButtons = displayGroups.map(group => {
        const row = document.createElement('div');
        row.className = 'display-group-row';
        const toggle = document.createElement('button');
        toggle.type = 'button';
        toggle.addEventListener('click', () => {
            const members = availableGroupMembers(group);
            const hidden = members.every(id => hiddenItems.has(id));
            for (const id of members) {
                if (hidden) hiddenItems.delete(id);
                else hiddenItems.add(id);
            }
            saveAssemblyVisibility();
            applyAssemblyPresentation();
        });
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.textContent = '×';
        remove.setAttribute('aria-label', 'Remove group ' + group.name);
        remove.addEventListener('click', () => {
            displayGroups = displayGroups.filter(item => item !== group);
            saveAssemblyVisibility();
            renderDisplayGroups();
            updateDisplayGroups();
            displayGroupsPanel.querySelector('summary').focus();
        });
        row.append(toggle, remove);
        return { row, toggle, group };
    });
    displayGroupList.replaceChildren(...displayGroupButtons.map(item => item.row));
}

function availableGroupMembers(group) {
    const current = new Set(assemblyItems.filter(item => item.mesh).map(item => item.id));
    return group.members.filter(id => current.has(id));
}

function updateDisplayGroups() {
    saveDisplayGroup.disabled = !hiddenItems.size;
    for (const { toggle, group } of displayGroupButtons) {
        const members = availableGroupMembers(group);
        const hidden = members.every(id => hiddenItems.has(id));
        toggle.disabled = !members.length;
        toggle.textContent = (hidden ? 'Show ' : 'Hide ') + group.name;
    }
}

function updateMeasurement() {
    if (!measurement) return;

    const available = Boolean(shown) && !modelError && !interaction?.active && !analysis?.active;
    measurement.setAvailable(available);
    if (!available) {
        measurement.setTarget(null, 'Open a part to measure its features.');
        return;
    }

    if (!isAssembly) {
        measurement.setTarget({ key: String(viewRevision), session: shown });
        return;
    }

    const leaf = assemblyItems.find(item => item.id === selectedItem && item.mesh);
    if (!leaf || hiddenItems.has(leaf.id)) {
        measurement.setTarget(null, 'Select a visible assembly part to measure its features.');
        return;
    }

    measurement.setTarget({ key: viewRevision + '/' + leaf.id, session: leaf.session, assembly: shown, placement: leaf.id, transform: leaf.transform });
}

function updateAssemblyControls() {
    const selectionDisabled = Boolean(interaction?.active);
    const selected = selectionDisabled ? null : assemblyRows.get(selectedItem);
    for (const { item, label, visibility, visibilityIcon, partIds, disclosure, children } of assemblyRows.values()) {
        const hidden = partIds.every(id => hiddenItems.has(id));
        label.disabled = selectionDisabled;
        label.setAttribute('aria-pressed', String(item === selected?.item));
        label.dataset.hidden = String(hidden);
        const action = hidden ? 'Show' : 'Hide';
        const description = partIds.length ? action + ' ' + item.label : item.label + ' unavailable';
        visibilityIcon.src = hidden ? '/icons/eye-closed.svg' : '/icons/eye-open.svg';
        visibility.title = description;
        visibility.setAttribute('aria-label', description);
        if (disclosure) {
            const expanded = expandedItems.has(item.id);
            const description = (expanded ? 'Collapse ' : 'Expand ') + item.label;
            disclosure.textContent = expanded ? '▾' : '▸';
            disclosure.title = description;
            disclosure.setAttribute('aria-expanded', String(expanded));
            disclosure.setAttribute('aria-label', description);
            children.hidden = !expanded;
        }
    }

    showAllParts.disabled = hiddenItems.size === 0;
    updateDisplayGroups();
    framePart.disabled = !selected?.partIds.length || Boolean(modelError);
    const item = selected?.item;
    partOrigin.textContent = item ? 'Origin (' + item.origin_mm.join(', ') + ') mm' : '';
    openSourcePart.hidden = !item || Boolean(item.error);
    if (item && !item.error) {
        openSourcePart.textContent = item.children ? 'Open assembly' : 'Open part';
        openSourcePart.href = '?session=' + encodeURIComponent(item.session);
    }
}

function setView(view) {
    model.setView(view);
    markView(view);
}

function markView(view) {
    for (const button of views) button.setAttribute('aria-pressed', String(button.dataset.view === view));
}

function enableCamera(enabled) {
    for (const button of [...views, fit]) button.disabled = !enabled;
}

function showStatus(message) {
    status.textContent = message ?? '';
    status.hidden = !message;
}

function setSheet(svg) {
    if (sheetUrl) URL.revokeObjectURL(sheetUrl);
    sheetUrl = svg ? URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' })) : null;
    if (sheetUrl) {
        sheet.src = sheetUrl;
    } else {
        sheet.removeAttribute('src');
    }
}

function setParameters(parameters) {
    const serialized = JSON.stringify(parameters);
    if (serialized === loadedParameters) return;

    loadedParameters = serialized;
    if (!parameters.length) closeParameters();
    parametersOpen.hidden = parameters.length === 0;
    if (!parameters.some(parameter => parameter.name === selectedParameter)) selectedParameter = null;

    const focused = document.activeElement?.dataset.parameter;
    parameterButtons.clear();
    const rows = parameters.map(parameter => {
        const row = document.createElement('tr');
        const name = document.createElement('th');
        name.scope = 'row';
        const filter = document.createElement('button');
        filter.type = 'button';
        filter.className = 'parameter-name';
        filter.dataset.parameter = parameter.name;
        filter.textContent = parameter.name;
        filter.addEventListener('click', () => selectParameter(selectedParameter === parameter.name ? null : parameter.name));
        parameterButtons.set(parameter.name, filter);
        name.append(filter);
        const value = document.createElement('td');
        value.className = 'parameter-value';
        value.textContent = String(parameter.value);
        const definition = document.createElement('td');
        definition.className = 'parameter-definition';
        if (typeof parameter.definition === 'number') {
            definition.textContent = 'Literal';
        } else {
            const formula = document.createElement('code');
            formula.textContent = parameterFormula(parameter.definition);
            definition.append(formula);
        }
        row.append(name, value, definition);
        return row;
    });
    parameterRows.replaceChildren(...rows);
    parameterButtons.get(focused)?.focus({ preventScroll: true });
}

function closeParameters() {
    if (parameterOverlayOpen) parametersPopover.hidePopover();
}

function selectParameter(name) {
    selectedParameter = name;
    updateParameterOverlay();
}

function updateParameterOverlay() {
    const driven = new Set();
    const faces = new Map();
    const dimensions = new Map();
    let mappedParts = 0;
    if (parameterOverlayOpen) {
        const parts = isAssembly ? assemblyItems.filter(item => item.mesh) : [{
            id: null,
            parameter_dependencies: standaloneDependencies,
            parameter_geometry: standaloneParameterGeometry,
        }];
        const matches = name => selectedParameter === null || name === selectedParameter;
        for (const part of parts) {
            if (hiddenItems.has(part.id)) continue;

            const matching = (part.parameter_geometry ?? []).filter(entry => matches(entry.name));
            if (matching.length || (part.parameter_dependencies ?? []).some(matches)) driven.add(part.id);

            const indices = new Set();
            let hasDimension = false;
            for (const entry of matching) {
                for (const index of entry.triangles ?? []) indices.add(index);
                for (const dimension of entry.dimensions ?? []) {
                    const endpoints = [JSON.stringify(dimension.from_mm), JSON.stringify(dimension.to_mm)].sort();
                    const key = JSON.stringify([dimension.kind, dimension.axis, dimension.value_mm, ...endpoints]);
                    if (!dimensions.has(key)) dimensions.set(key, dimension);
                    hasDimension = true;
                }
            }
            if (indices.size) faces.set(part.id, indices);
            if (indices.size || hasDimension) mappedParts++;
        }
    }

    parameterDimensions = [...dimensions.values()];
    const redrawn = !modelError && model?.setParameterFaces(faces);
    if (!redrawn) paintParameterDimensions();

    for (const { label, partIds } of assemblyRows.values()) {
        label.dataset.parameterDriven = String(partIds.some(id => driven.has(id)));
    }
    const message = driven.size === 1 ? '1 driven part' : driven.size + ' driven parts';
    const geometry = mappedParts ? '' : ' · No mapped geometry';
    parameterHighlightStatus.textContent = driven.size ? message + geometry : 'No visible driven parts';
    parameterShowAll.disabled = selectedParameter === null;
    for (const [name, button] of parameterButtons) button.setAttribute('aria-pressed', String(name === selectedParameter));
}

function paintParameterDimensions() {
    if (!parameterOverlayOpen || !model || modelError || !parameterDimensions.length) {
        if (!parameterDimensionOverlay.hasAttribute('hidden')) {
            parameterDimensionOverlay.replaceChildren();
            parameterDimensionOverlay.toggleAttribute('hidden', true);
        }
        return;
    }

    const projection = model.overlayProjection();
    const { projectDetail, projectSegment, isVisible } = projection;
    const visible = point => isVisible(projectDetail(point), annotationDepthToleranceMm);
    const labels = [];
    const graphics = [];
    const shownCoordinates = [];
    for (const dimension of parameterDimensions) {
        const { from_mm: from, to_mm: to } = dimension;
        const coordinate = dimension.kind === 'coordinate';
        const referenceVisible = visible(to);
        if (coordinate && !referenceVisible) continue;

        const datumVisible = visible(from);
        if (!datumVisible && !referenceVisible) {
            const segment = projectSegment(from, to);
            if (!segment) continue;

            const fraction = (segment.fromT + segment.toT) / 2;
            const midpoint = from.map((value, axis) => value + (to[axis] - value) * fraction);
            if (!visible(midpoint)) continue;
        }

        let tipOnly = false;
        if (coordinate) {
            if (shownCoordinates.some(other => sameCoordinatePlane(dimension, other))) continue;

            shownCoordinates.push(dimension);
            const midpoint = from.map((value, axis) => (value + to[axis]) / 2);
            tipOnly = !datumVisible || !visible(midpoint);
        }
        const options = { labels, skipOverlappingLabels: selectedParameter === null, tipOnly };
        graphics.push(...dimensionGraphics(dimension, projection, options));
    }
    for (const { text, x, y } of labels) graphics.push(valueLabel(text, x, y));
    parameterDimensionOverlay.replaceChildren(...graphics);
    parameterDimensionOverlay.toggleAttribute('hidden', !graphics.length);
}

function sameCoordinatePlane(a, b) {
    if (a.axis !== b.axis || a.value_mm !== b.value_mm) return false;

    const vector = a.to_mm.map((value, axis) => value - a.from_mm[axis]);
    const sameDirection = vector.every((value, axis) => Math.abs(value - (b.to_mm[axis] - b.from_mm[axis])) < 1e-6);
    if (!sameDirection) return false;

    const separation = vector.reduce((sum, value, axis) => sum + value * (a.to_mm[axis] - b.to_mm[axis]), 0);
    return Math.abs(separation) < Math.hypot(...vector) * 1e-6;
}

function parameterFormula(definition, nested = false) {
    if (typeof definition === 'number') {
        return nested && definition < 0 ? '(' + definition + ')' : String(definition);
    }
    if (typeof definition?.param === 'string') return definition.param;
    if (!Array.isArray(definition?.expr)) return '—';

    const [operator, left, right] = definition.expr;
    const symbol = parameterOperators[operator];
    if (!symbol || !Object.hasOwn(parameterOperators, operator)) return '—';

    const formula = parameterFormula(left, true) + ' ' + symbol + ' ' + parameterFormula(right, true);
    return nested ? '(' + formula + ')' : formula;
}

function clearPart(message) {
    analysis?.setTarget(null);
    shown = null;
    interaction?.setTarget(null);
    loaded = null;
    loadedStamp = null;
    loadedModel = null;
    standaloneDependencies = [];
    standaloneParameterGeometry = [];
    drawingSvg = null;
    partInfo.textContent = '';
    partInfo.title = '';
    drawingOpen.disabled = true;
    drawingOpen.hidden = false;
    setParameters([]);
    setAssemblyItems(null, true);
    if (drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();

    if (!modelError) model?.setMesh(null);
    enableCamera(false);
    updateMeasurement();
    showStatus(message);
}

async function refresh() {
    pending?.abort();
    const controller = new AbortController();
    pending = controller;
    const options = { signal: controller.signal };
    try {
        const catalog = await fetch('/api/sessions', options);
        if (!catalog.ok) throw new Error('Could not list saved CAD workspaces.');

        const { sessions, initial } = await catalog.json();
        if (controller.signal.aborted) return;

        updateWorkspaces(sessions, initial);
        if (!selected) {
            clearPart('Save a part with atk-cad-cli to see it here.');
            return;
        }

        const query = new URLSearchParams({ session: selected });
        if (shown === selected && loadedStamp) query.set('known', loadedStamp);
        const response = await fetch('/api/view?' + query, options);
        if (response.status === 204) return;
        const data = await response.text();
        if (controller.signal.aborted) return;

        const { parameters = [], ...part } = JSON.parse(data);
        if (!response.ok) throw new Error(part.error || 'Could not read the saved part.');
        loadedStamp = response.headers.get('X-CAD-View-Revision');
        if (shown === selected && loaded === data) return;

        setParameters(parameters);
        const changedWorkspace = shown !== selected;
        const modelData = JSON.stringify(part);
        loaded = data;
        if (!changedWorkspace && loadedModel === modelData) {
            updateParameterOverlay();
            return;
        }

        loadedModel = modelData;
        analysis?.setTarget(null);
        interaction?.setTarget(null);
        if (changedWorkspace && drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();
        if (changedWorkspace) closeParameters();

        shown = selected;
        viewRevision += 1;
        partInfo.textContent = part.name + ' · ' + part.size_mm.join(' × ') + ' mm';
        partInfo.title = partInfo.textContent;
        standaloneDependencies = part.mesh ? (part.parameter_dependencies ?? []) : [];
        standaloneParameterGeometry = part.mesh ? (part.parameter_geometry ?? []) : [];
        setAssemblyItems(part.assembly_items, changedWorkspace, part.assembly_tree, part.project_key);

        if (!modelError) {
            if (changedWorkspace) {
                setView('iso');
                model.fit();
            }

            if (part.assembly_items) {
                model.setMeshes(assemblyItems, !changedWorkspace, hiddenItems, selectedItem);
            } else {
                model.setMesh(part.mesh, !changedWorkspace);
            }
        }

        if (pendingPlacement) {
            focusPlacement(pendingPlacement);
            pendingPlacement = null;
        }
        if (!modelError && part.joints?.length) {
            const labels = new Map([...assemblyRows].map(([id, row]) => [id, row.item.label]));
            interaction?.setTarget(shown, part.joints, part.pose, labels, part.revision);
        }

        if (!modelError && part.assembly_items) analysis?.setTarget(shown, part.revision, part.assembly_items);
        drawingSvg = part.drawing_svg;
        drawingTitle.textContent = part.name + ' · Engineering drawing';
        drawingOpen.disabled = !drawingSvg;
        drawingOpen.hidden = Boolean(part.assembly_items);
        if (drawingPopover.matches(':popover-open')) setSheet(drawingSvg);

        updateParameterOverlay();
        enableCamera(!modelError);
        updateMeasurement();
        showStatus(modelError);
    } catch (error) {
        if (!controller.signal.aborted) clearPart(error.message);
    } finally {
        if (pending === controller) pending = null;
    }
}

void refresh();
setInterval(() => {
    if (!document.hidden && !pending && !workspacePicker.open) void refresh();
}, 1800);
document.addEventListener('visibilitychange', () => {
    if (!document.hidden && !workspacePicker.open) void refresh();
});
