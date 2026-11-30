import { ModelView } from './model.js';
import { MeasurementOverlay } from './measure.js';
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
const canvas = document.querySelector('#model');
const assemblyToggle = document.querySelector('#assembly-toggle');
const assemblyPanel = document.querySelector('#assembly-panel');
const assemblyList = document.querySelector('#assembly-items');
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
let drawingSvg = null;
let sheetUrl = null;
let pending = null;
let model = null;
let measurement = null;
let modelError = null;
let viewRevision = 0;
let isAssembly = false;
let assemblyItems = [];
let assemblyRows = new Map();
const hiddenItems = new Set();
const expandedItems = new Set();
let selectedItem = null;
const projectBrowser = new ProjectBrowser(workspacePicker, selectWorkspace);

try {
    model = new ModelView(canvas, () => markView(model.perspective ? 'perspective' : null), selectItem);
    measurement = new MeasurementOverlay(model);
    model.measurement = measurement;
} catch (error) {
    modelError = error.message;
}

canvas.addEventListener('webglcontextlost', event => {
    event.preventDefault();
    modelError = 'The 3D context was lost. Reload the viewer to reconnect.';
    enableCamera(false);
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
    if (event.key === 'Escape' && measurement?.active && !workspacePicker.open && !drawingPopover.matches(':popover-open')) {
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
    applyAssemblyPresentation();
});
framePart.addEventListener('click', () => {
    if (!modelError) model.framePart(selectedItem);
});
drawingPopover.addEventListener('beforetoggle', event => {
    setSheet(event.newState === 'open' ? drawingSvg : null);
});

function openWorkspacePicker() {
    if (drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();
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
    if (revealed && alreadySelected) applyAssemblyPresentation();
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

function setAssemblyItems(items, changedWorkspace, tree) {
    isAssembly = Boolean(items);
    assemblyItems = items ?? [];
    const ids = new Set(assemblyItems.map(item => item.id));
    if (changedWorkspace) {
        hiddenItems.clear();
        expandedItems.clear();
        selectedItem = null;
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
    if (!modelError) model?.setPresentation(hiddenItems, selectedItem);
    updateAssemblyControls();
    updateMeasurement();
}

function updateMeasurement() {
    if (!measurement) return;

    const available = Boolean(shown) && !modelError;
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

    measurement.setTarget({ key: viewRevision + '/' + leaf.id, session: leaf.session, placement: leaf.id, transform: leaf.transform });
}

function updateAssemblyControls() {
    const selected = assemblyRows.get(selectedItem);
    for (const { item, label, visibility, visibilityIcon, partIds, disclosure, children } of assemblyRows.values()) {
        const hidden = partIds.every(id => hiddenItems.has(id));
        label.setAttribute('aria-pressed', String(item.id === selectedItem));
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

function clearPart(message) {
    shown = null;
    loaded = null;
    drawingSvg = null;
    partInfo.textContent = '';
    partInfo.title = '';
    drawingOpen.disabled = true;
    drawingOpen.hidden = false;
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

        const response = await fetch('/api/view?session=' + encodeURIComponent(selected), options);
        const data = await response.text();
        if (controller.signal.aborted) return;

        const part = JSON.parse(data);
        if (!response.ok) throw new Error(part.error || 'Could not read the saved part.');
        if (shown === selected && loaded === data) return;

        const changedWorkspace = shown !== selected;
        if (changedWorkspace && drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();

        shown = selected;
        loaded = data;
        viewRevision += 1;
        partInfo.textContent = part.name + ' · ' + part.size_mm.join(' × ') + ' mm';
        partInfo.title = partInfo.textContent;
        setAssemblyItems(part.assembly_items, changedWorkspace, part.assembly_tree);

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

        drawingSvg = part.drawing_svg;
        drawingTitle.textContent = part.name + ' · Engineering drawing';
        drawingOpen.disabled = !drawingSvg;
        drawingOpen.hidden = Boolean(part.assembly_items);
        if (drawingPopover.matches(':popover-open')) setSheet(drawingSvg);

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
