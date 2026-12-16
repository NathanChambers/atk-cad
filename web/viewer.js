import { ModelView } from './model.js';
import { DatumInspector } from './datums.js';
import { AssemblyInteraction } from './interact.js';
import { KinematicsReview } from './kinematics.js';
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
const assemblyFilter = document.querySelector('#assembly-filter');
const assemblyFilterStatus = document.querySelector('#assembly-filter-status');
const collapseAssembly = document.querySelector('#collapse-assembly');
const displayGroupsPanel = document.querySelector('#display-groups');
const displayGroupList = document.querySelector('#display-group-list');
const displayGroupForm = document.querySelector('#display-group-form');
const displayGroupName = document.querySelector('#display-group-name');
const saveDisplayGroup = document.querySelector('#save-display-group');
const showAllParts = document.querySelector('#show-all-parts');
const framePart = document.querySelector('#frame-part');
const isolateSelection = document.querySelector('#isolate-assembly-selection');
const isolateIcon = isolateSelection.querySelector('img');
const isolationStatus = document.querySelector('#isolation-status');
const ghostSurroundings = document.querySelector('#ghost-assembly-surroundings');
const sectionButton = document.querySelector('#section-assembly');
const sectionControls = document.querySelector('#section-controls');
const sectionPlane = document.querySelector('#section-plane');
const sectionOffset = document.querySelector('#section-offset');
const sectionOffsetValue = document.querySelector('#section-offset-value');
const sectionFlip = document.querySelector('#section-flip');
const assemblySelection = document.querySelector('#assembly-selection');
const assemblyPlacementDetails = document.querySelector('#assembly-placement-details');
const selectionBreadcrumb = document.querySelector('#selection-breadcrumb');
const copyReview = document.querySelector('#copy-review-context');
const reviewLink = document.querySelector('#review-context-link');
const reviewStatus = document.querySelector('#review-context-status');
const partOrigin = document.querySelector('#part-origin');
const partDatumBindings = document.querySelector('#part-datum-bindings');
const openSourcePart = document.querySelector('#open-source-part');

let workspaces = [];
const initialLocation = new URL(location.href);
let selected = initialLocation.searchParams.get('session');
let pendingPlacement = initialLocation.searchParams.get('item');
let pendingReview = initialLocation.searchParams.get('review');
let pendingDatum = initialLocation.searchParams.get('datum');
let savedRevision = null;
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
let assemblyItems = [];
let assemblyRows = new Map();
const hiddenItems = new Set();
let isolatedView = null;
let ghostRoots = [];
let sectionAnchor = null;
let sectionDatums = {};
let sectionDatumContexts = {};
let visibilityKey = null;
let displayGroups = [];
let displayGroupButtons = [];
const expandedItems = new Set();
let selectedItems = [];
const projectBrowser = new ProjectBrowser(workspacePicker, selectWorkspace);
const kinematics = new KinematicsReview(() => !modelError && model, () => {
    interaction?.close();
    measurement?.setMode(null);
    datumInspector.close();
    closeParameters();
    if (matchMedia('(max-width: 740px)').matches) showAssemblyPanel(false);
});
const datumInspector = new DatumInspector(
    () => !modelError && model?.overlayProjection(),
    () => {
        kinematics.close();
        interaction?.close();
        measurement?.clear();
        closeParameters();
        if (drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();
    },
    (name, placement) => {
        const url = new URL('/', location.href);
        url.searchParams.set('session', shown);
        if (placement) url.searchParams.set('item', placement);
        url.searchParams.set('datum', name);
        return url;
    }
);

try {
    model = new ModelView(canvas, () => markView(model.perspective ? 'perspective' : null), selectItem, () => {
        paintParameterDimensions();
        datumInspector.paint();
        kinematics.paint();
        if (interaction?.active) interaction.paint();
    });
    measurement = new MeasurementOverlay(model);
    model.measurement = measurement;
    model.datumInspector = datumInspector;
    interaction = new AssemblyInteraction(model, active => {
        if (active) {
            kinematics.close();
            closeParameters();
            datumInspector.close();
            clearReviewPresentation();
        }
        applyAssemblyPresentation();
    });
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
    datumInspector.paint();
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

    if (datumInspector.open) {
        event.preventDefault();
        datumInspector.close();
        return;
    }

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
assemblyFilter.addEventListener('input', updateAssemblyControls);
collapseAssembly.addEventListener('click', () => {
    expandedItems.clear();
    updateAssemblyControls();
});
showAllParts.addEventListener('click', () => {
    if (isolatedView) isolatedView.hidden.clear();
    else {
        hiddenItems.clear();
        saveAssemblyVisibility();
    }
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
    if (!modelError) {
        revealPlacements(selectedItems, true);
        model.focusRegion(selectedItems);
    }
});
copyReview.addEventListener('click', copyReviewContext);
isolateSelection.addEventListener('click', () => {
    if (isolatedView) restoreIsolatedView();
    else isolateSelectedPlacement();
});
ghostSurroundings.addEventListener('click', () => {
    if (ghostRoots.length) ghostRoots = [];
    else {
        ghostRoots = selectedItems;
    }
    applyAssemblyPresentation();
});
sectionButton.addEventListener('click', () => {
    if (sectionAnchor) sectionAnchor = null;
    else {
        const bounds = model.savedPlacementBounds(selectedItems);
        sectionAnchor = { placement: primaryPlacement(), origin: bounds?.center ?? model.bounds.center };
        const extent = Math.ceil(model.bounds.extent);
        sectionOffset.min = String(-extent);
        sectionOffset.max = String(extent);
        sectionOffset.value = '0';
        sectionFlip.checked = false;
    }
    updateSectionPlane();
    updateAssemblyControls();
});
sectionPlane.addEventListener('change', updateSectionPlane);
sectionOffset.addEventListener('input', updateSectionPlane);
sectionFlip.addEventListener('change', updateSectionPlane);
drawingPopover.addEventListener('beforetoggle', event => {
    if (event.newState === 'open') {
        closeParameters();
        datumInspector.close();
    }
    setSheet(event.newState === 'open' ? drawingSvg : null);
});
parametersOpen.addEventListener('click', () => {
    if (parameterOverlayOpen) {
        closeParameters();
        return;
    }
    interaction?.close();
    datumInspector.close();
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
    button.addEventListener('click', () => {
        kinematics.close();
        closeParameters();
        datumInspector.close();
    });
}

function openWorkspacePicker() {
    if (drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();
    closeParameters();
    datumInspector.close();
    interaction?.close();
    void projectBrowser.open(selected);
}

const tabCameras = new Map();
let explorerTree = [];
let featureRevision = null;
let sourceFeatures = [];
async function loadSourceFeatures() {
    if (!shown || explorerTree.length || featureRevision === viewRevision) return;
    const requested = viewRevision;
    featureRevision = requested;
    sourceFeatures = [];
    try {
        const response = await fetch('/api/measure?session=' + encodeURIComponent(shown));
        const data = await response.json();
        if (requested !== viewRevision || !data.ok) return;
        sourceFeatures = data.result.features.map(feature => ({id:feature.id, name:feature.label || feature.id, feature}));
        window.dispatchEvent(new Event('atk-assets-changed'));
    } catch {
        if (requested === viewRevision) featureRevision = null;
    }
}
let explorerLibrary = new Map();
async function refreshExplorerLibrary() {
    try {
        const response = await fetch('/api/library', {cache: 'no-store'});
        if (!response.ok) return;
        const {assets} = await response.json();
        const rows = new Map(assets.map(asset => [asset.session, {
            id: asset.session, name: asset.name, tag: asset.session,
            folder: asset.folder || (asset.kind === 'assembly' ? 'Assemblies' : 'Parts'),
            uses: [], live: true
        }]));
        for (const asset of assets) {
            for (const use of asset.used_in) rows.get(use.session)?.uses.push('atk://cad/cad-' + asset.session);
        }
        explorerLibrary = rows;
    } catch {
        // Native session IDs remain available during a library refresh.
    }
}
function explorerPlacement(item) {
    const key = item.id.split('/').pop();
    const name = item.label === item.session && key !== item.label ? key + ' · ' + item.label : item.label;
    return { id: item.id, name: name || key, source: item.session, children: item.children?.map(explorerPlacement) };
}

window.ATKExplorer?.mount({
    tool: 'cad',
    assets: () => workspaces.map(id => explorerLibrary.get(id) || { id }),
    current: () => selected,
    version: () => [viewRevision, sourceFeatures.length],
    refresh: refreshExplorerLibrary,
    open: item => selectWorkspace(item.id),
    mode: (mode, open) => {
        if (!open || mode !== 'Structure') return;
        if (explorerTree.length) showAssemblyPanel(false);
        else void loadSourceFeatures();
    },
    structure: () => explorerTree.length ? explorerTree.map(explorerPlacement) : sourceFeatures,
    select: part => {
        if (part.feature) {
            measurement.setMode('inspect');
            measurement.inspectFeature(part.feature);
        } else focusPlacement(part.id);
    },
    actions: part => part.feature ? {'Clear measurement': () => measurement.setMode(null)} : ({
        'Isolate': () => {
            if (isolatedView) restoreIsolatedView();
            focusPlacement(part.id);
            isolateSelectedPlacement();
        },
        'Context': () => {
            if (isolatedView) restoreIsolatedView();
            focusPlacement(part.id);
            ghostRoots = [part.id];
            applyAssemblyPresentation();
        },
        'Instances': () => {
            if (isolatedView) restoreIsolatedView();
            ghostRoots = [];
            const matches = [...assemblyRows].filter(([, row]) => row.item.session === part.source).map(([id]) => id);
            revealPlacements(matches, false);
            setSelection(matches);
            model?.focusRegion(matches);
        },
        'Reset view': () => {
            if (isolatedView) restoreIsolatedView();
            ghostRoots = [];
            setSelection([]);
            model?.fit();
        }
    })
});

function selectWorkspace(id, item = null) {
    if (shown && shown !== id && model && !modelError) {
        tabCameras.set(shown, {camera: model.reviewCamera(), selection: selectedItems.slice(), ghost: ghostRoots.slice()});
    }
    workspacePicker.close();
    const url = new URL(location.href);
    url.searchParams.set('session', id);
    if (item) url.searchParams.set('item', item);
    else url.searchParams.delete('item');
    url.searchParams.delete('review');
    url.searchParams.delete('datum');
    history.replaceState(null, '', url);

    pendingReview = null;
    pendingDatum = null;
    reviewStatus.textContent = '';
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

function focusPlacement(id, persistVisibility = true) {
    if (!assemblyRows.has(id)) return;

    if (!inIsolatedBranch(id)) restoreIsolatedView();

    assemblyFilter.value = '';
    revealPlacements([id], persistVisibility);
    showAssemblyPanel(true);
    selectItem(id);
    if (!modelError) model?.framePart(id);
}

function revealPlacements(selection, persistVisibility) {
    const visibility = isolatedView?.hidden ?? hiddenItems;
    let revealed = false;
    for (const id of selection) {
        for (const partId of assemblyRows.get(id)?.partIds ?? []) {
            if (visibility.delete(partId)) revealed = true;
        }
    }
    if (revealed) {
        if (persistVisibility && !isolatedView) saveAssemblyVisibility();
        applyAssemblyPresentation();
    }
}

function isolateSelectedPlacement() {
    if (modelError || interaction?.active || !selectedItems.some(hasPlacementGeometry)) return;

    isolatedView = {
        roots: selectedItems.filter(hasPlacementGeometry),
        camera: model.reviewCamera(),
        hidden: new Set(),
        ghostRoots,
        sectionAnchor,
        sectionPlane: sectionPlane.value,
        sectionOffset: sectionOffset.value,
        sectionFlip: sectionFlip.checked,
    };
    ghostRoots = [];
    for (const id of isolatedView.roots) expandedItems.add(id);
    applyAssemblyPresentation();
    model.focusRegion(isolatedView.roots);
}

function restoreIsolatedView() {
    const previous = isolatedView;
    if (!previous) return;

    isolatedView = null;
    if (!interaction?.active) {
        ghostRoots = previous.ghostRoots.filter(hasPlacementGeometry);
        sectionAnchor = previous.sectionAnchor;
        if (Array.from(sectionPlane.options).some(option => option.value === previous.sectionPlane)) {
            sectionPlane.value = previous.sectionPlane;
        }
        sectionOffset.value = previous.sectionOffset;
        sectionFlip.checked = previous.sectionFlip;
    }
    updateSectionPlane();
    setSelection(previous.roots.filter(hasPlacementGeometry));
    if (modelError) return;

    model.restoreReviewCamera(previous.camera);
    markView(model.perspective ? 'perspective' : null);
}

function clearReviewPresentation() {
    ghostRoots = [];
    sectionAnchor = null;
    updateSectionPlane();
    applyAssemblyPresentation();
}

function setSectionDatums(datums = {}, contexts = {}) {
    sectionDatums = datums;
    sectionDatumContexts = contexts;
    const previous = sectionPlane.value;
    sectionPlane.querySelector('optgroup')?.remove();
    const axes = Object.entries(datums).filter(([, datum]) => datum.kind === 'axis');
    if (!axes.length) return;

    const choices = document.createElement('optgroup');
    choices.label = 'Planes along datum axes';
    for (const [name] of axes) choices.append(new Option('Along ' + name, 'datum:' + name));
    sectionPlane.append(choices);
    if (Array.from(sectionPlane.options).some(option => option.value === previous)) sectionPlane.value = previous;
}

function updateSectionPlane() {
    if (modelError || !model) return;
    if (!sectionAnchor) {
        if (model.section) model.setSection(null);
        return;
    }

    const choice = sectionPlane.value;
    const datum = sectionDatums[choice.slice(6)];
    const isDatum = choice.startsWith('datum:') && datum?.kind === 'axis';
    let origin = isDatum ? datum.origin_mm : sectionAnchor.origin;
    let normal = isDatum ? datum.basis[1] : ['x', 'y', 'z'].map(axis => Number(choice === axis));
    if (isDatum && assemblyRows.get(sectionAnchor.placement)?.item.datum_axis === choice.slice(6)) {
        const frame = sectionDatumContexts[sectionAnchor.placement];
        if (frame) {
            const rotate = point => point.map((_, axis) =>
                frame.axes.reduce((sum, vector, index) => sum + point[index] * vector[axis], 0));
            origin = rotate(origin).map((value, axis) => value + frame.translation_mm[axis]);
            normal = rotate(normal);
        }
    }
    const offset = Number(sectionOffset.value);
    origin = origin.map((value, axis) => value + normal[axis] * offset);
    if (sectionFlip.checked) normal = normal.map(value => -value);

    sectionOffsetValue.value = offset + ' mm';
    model.setSection({ origin, normal });
}

function inIsolatedBranch(id) {
    return !isolatedView || isolatedView.roots.some(root => id === root || id.startsWith(root + '/'));
}

function presentationHiddenItems() {
    if (!isolatedView) return hiddenItems;

    const outside = assemblyItems.filter(item => !inIsolatedBranch(item.id)).map(item => item.id);
    return new Set([...outside, ...isolatedView.hidden]);
}

async function copyReviewContext() {
    const selection = selectedItems;
    const placements = selection.filter(hasPlacementGeometry);
    const placement = placements.at(-1);
    const bounds = model.savedPlacementBounds(placements);
    if (!bounds || !shown || !savedRevision) return;

    const context = {
        version: 1,
        assembly: shown,
        revision: savedRevision,
        placement,
        ...(placements.length > 1 ? { placements } : {}),
        bounds_mm: { min: bounds.min, max: bounds.max },
        camera: model.reviewCamera(),
    };
    const url = new URL('/', location.href);
    url.searchParams.set('session', shown);
    url.searchParams.set('item', placement);
    const encoded = JSON.stringify(context);
    url.searchParams.set('review', encoded);
    const link = url.toString();
    if (encoded.length > 4096) {
        reviewStatus.textContent = 'Select fewer placements to copy a review link.';
        return;
    }
    try {
        await navigator.clipboard.writeText(link);
        if (selectedItems !== selection || shown !== context.assembly) return;
        reviewLink.hidden = true;
        reviewStatus.textContent = 'Review link copied.';
    } catch {
        if (selectedItems !== selection || shown !== context.assembly) return;
        reviewLink.value = link;
        reviewLink.hidden = false;
        reviewLink.select();
        reviewStatus.textContent = 'Copy the selected review link.';
    }
}

function openReviewContext(encoded, placement) {
    const context = readReviewContext(encoded);
    if (!context || context.assembly !== shown || context.placement !== placement) {
        reviewStatus.textContent = 'This review context could not be opened.';
        return;
    }
    const placements = context.placements ?? [placement];
    if (!placements.every(hasPlacementGeometry)) {
        reviewStatus.textContent = 'A placement in the review link is unavailable in this assembly.';
        return;
    }
    revealPlacements(placements, false);
    setSelection(placements);
    if (context.revision !== savedRevision) {
        reviewStatus.textContent = 'The assembly changed since this review link was copied. Showing its current region.';
        if (!modelError) model.focusRegion(placements);
        return;
    }
    if (modelError) return;

    model.restoreReviewCamera(context.camera);
    markView(model.perspective ? 'perspective' : null);
}

function readReviewContext(encoded) {
    if (encoded.length > 4096) return null;
    try {
        const context = JSON.parse(encoded);
        const { camera, bounds_mm: bounds } = context;
        const vector = value => Array.isArray(value) && value.length === 3 && value.every(Number.isFinite);
        const validRevision = typeof context.revision === 'string' && /^[0-9a-f]{16}$/.test(context.revision);
        const validBounds = vector(bounds?.min) && vector(bounds?.max) && bounds.min.every((value, axis) => value <= bounds.max[axis]);
        const validPitch = Number.isFinite(camera?.pitch) && Math.abs(camera.pitch) <= Math.PI / 2;
        const validScale = Number.isFinite(camera?.scale_mm) && camera.scale_mm > 0;
        const validCamera = vector(camera?.target_mm) && Number.isFinite(camera.yaw) && typeof camera.perspective === 'boolean';
        const placements = context.placements;
        const validPlacements = placements === undefined || (Array.isArray(placements)
            && placements.at(-1) === context.placement
            && placements.every(id => typeof id === 'string' && id.length > 0)
            && new Set(placements).size === placements.length);
        if (context.version === 1 && validRevision && validBounds && validPitch && validScale && validCamera && validPlacements) return context;
    } catch {
        return null;
    }
    return null;
}

function updateWorkspaces(ids, initial) {
    if (ids.join('|') !== workspaces.join('|')) void refreshExplorerLibrary();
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
        assemblyFilter.value = '';
        assemblyPlacementDetails.open = false;
        selectedItems = [];
        isolatedView = null;
        ghostRoots = [];
        sectionAnchor = null;
    }
    if (visibilityKey !== key || changedWorkspace) {
        restoreAssemblyVisibility(key);
        renderDisplayGroups();
    }
    for (const id of hiddenItems) {
        if (!ids.has(id)) hiddenItems.delete(id);
    }

    assemblyToggle.hidden = !items;
    if (!items || changedWorkspace) showAssemblyPanel(Boolean(items) && !document.body.classList.contains('atk-expanded'));

    const active = document.activeElement;
    const focusedId = active?.closest('[data-assembly-id]')?.dataset.assemblyId;
    const before = assemblyRows.get(focusedId);
    const focusedControl = ['disclosure', 'visibility', 'label'].find(name => before?.[name] === active);
    assemblyRows = new Map();
    const rootItems = tree ?? assemblyItems;
    explorerTree = rootItems;
    assemblyList.replaceChildren(...rootItems.map(item => createAssemblyRow(item, 0)));
    const names = new Map();
    for (const { item } of assemblyRows.values()) names.set(item.label, (names.get(item.label) ?? 0) + 1);
    for (const { item, placementKey } of assemblyRows.values()) placementKey.hidden = names.get(item.label) < 2;
    selectedItems = selectedItems.filter(id => assemblyRows.has(id));
    if (isolatedView) {
        isolatedView.roots = isolatedView.roots.filter(hasPlacementGeometry);
        if (!isolatedView.roots.length) isolatedView = null;
    }
    ghostRoots = ghostRoots.filter(hasPlacementGeometry);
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
    const line = document.createElement('div');
    line.className = 'assembly-line';
    line.dataset.nested = String(depth > 0);
    line.style.setProperty('--assembly-indent', Math.min(depth, 7) * 10 + 'px');
    const label = document.createElement('button');
    label.type = 'button';
    label.className = 'assembly-label';
    label.setAttribute('aria-label', item.label);
    label.setAttribute('aria-description', item.id);
    label.title = item.label + ' · ' + item.id;
    label.addEventListener('click', event => selectItem(item.id, event.ctrlKey || event.metaKey));
    const name = document.createElement('span');
    name.className = 'assembly-name';
    name.textContent = item.label;
    const placementKey = document.createElement('span');
    placementKey.className = 'assembly-placement-key';
    placementKey.textContent = item.id.split('/').at(-1);
    placementKey.hidden = true;
    label.append(name, placementKey);

    const partIds = assemblyItems.filter(part => part.mesh && (part.id === item.id || part.id.startsWith(item.id + '/'))).map(part => part.id);
    const visibility = document.createElement('button');
    visibility.type = 'button';
    visibility.className = 'icon-control assembly-visibility';
    visibility.disabled = !partIds.length;
    const visibilityIcon = document.createElement('img');
    visibilityIcon.width = 15;
    visibilityIcon.height = 15;
    visibilityIcon.alt = '';
    visibilityIcon.draggable = false;
    visibility.append(visibilityIcon);
    visibility.addEventListener('click', () => {
        const scopedIds = partIds.filter(inIsolatedBranch);
        const hidden = isolatedView?.hidden ?? hiddenItems;
        if (scopedIds.every(id => hidden.has(id))) {
            for (const id of scopedIds) hidden.delete(id);
        } else {
            for (const id of scopedIds) hidden.add(id);
        }
        if (!isolatedView) saveAssemblyVisibility();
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
        line.append(disclosure);
    } else {
        const marker = document.createElement('span');
        marker.className = 'assembly-leaf-marker';
        marker.setAttribute('aria-hidden', 'true');
        line.append(marker);
    }

    line.append(label);
    if (children) {
        const count = document.createElement('span');
        count.className = 'assembly-child-count';
        count.textContent = item.children.length;
        count.title = item.children.length + ' direct placements';
        line.append(count);
    }
    line.append(visibility);
    row.append(line);
    if (item.error) {
        const notice = document.createElement('span');
        notice.className = 'assembly-error';
        notice.textContent = item.error;
        row.append(notice);
    }
    if (children) row.append(children);

    assemblyRows.set(item.id, { row, item, label, placementKey, visibility, visibilityIcon, partIds, disclosure, children });
    return row;
}

function primaryPlacement() {
    return selectedItems.at(-1) ?? null;
}

function hasPlacementGeometry(id) {
    return Boolean(assemblyRows.get(id)?.partIds.length);
}

function selectItem(id, extend = false) {
    if (interaction?.active) return;
    if (id !== null && !assemblyRows.has(id)) return;
    if (extend) {
        if (id === null) return;
        const selection = selectedItems.includes(id)
            ? selectedItems.filter(item => item !== id)
            : [...selectedItems, id];
        setSelection(selection);
    } else {
        setSelection(id === null ? [] : [id]);
    }
}

function setSelection(selection) {
    for (const id of selection) {
        for (let separator = id.lastIndexOf('/'); separator !== -1; separator = id.lastIndexOf('/', separator - 1)) {
            expandedItems.add(id.slice(0, separator));
        }
    }

    selectedItems = selection;
    reviewLink.hidden = true;
    reviewStatus.textContent = '';
    applyAssemblyPresentation();
}

function applyAssemblyPresentation() {
    if (!modelError) model?.setPresentation(presentationHiddenItems(), interaction?.active ? [] : selectedItems, ghostRoots);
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

    const available = Boolean(shown) && !modelError && !interaction?.active;
    measurement.setAvailable(available);
    if (!available) {
        measurement.setTarget(null, 'Open a part to measure its features.');
        return;
    }

    if (!isAssembly) {
        measurement.setTarget({ key: String(viewRevision), session: shown });
        return;
    }

    const primary = primaryPlacement();
    const leaf = assemblyItems.find(item => item.id === primary && item.mesh);
    if (!leaf || presentationHiddenItems().has(leaf.id) || model.isGhosted(leaf.id)) {
        measurement.setTarget(null, 'Select a visible assembly part to measure its features.');
        return;
    }

    measurement.setTarget({ key: viewRevision + '/' + leaf.id, session: leaf.session, assembly: shown, placement: leaf.id, transform: leaf.transform });
}

function updateAssemblyControls() {
    const selectionDisabled = Boolean(interaction?.active);
    const selected = selectionDisabled ? null : assemblyRows.get(primaryPlacement());
    const presentationHidden = presentationHiddenItems();
    const filter = filteredPlacements();
    for (const { row, item, label, visibility, visibilityIcon, partIds, disclosure, children } of assemblyRows.values()) {
        const available = partIds.some(inIsolatedBranch);
        const hidden = partIds.every(id => presentationHidden.has(id));
        row.hidden = Boolean((isolatedView && !available) || (filter && !filter.visible.has(item.id)));
        label.disabled = selectionDisabled || !inIsolatedBranch(item.id);
        visibility.disabled = !available;
        label.setAttribute('aria-pressed', String(!selectionDisabled && selectedItems.includes(item.id)));
        label.dataset.hidden = String(hidden);
        const action = hidden ? 'Show' : 'Hide';
        const description = partIds.length ? action + ' ' + item.label : item.label + ' unavailable';
        visibilityIcon.src = hidden ? '/icons/eye-closed.svg' : '/icons/eye-open.svg';
        visibility.title = description;
        visibility.setAttribute('aria-label', description);
        if (disclosure) {
            const forcedOpen = Boolean(filter?.ancestors.has(item.id));
            const expanded = forcedOpen || expandedItems.has(item.id);
            const description = (expanded ? 'Collapse ' : 'Expand ') + item.label;
            disclosure.textContent = expanded ? '▾' : '▸';
            disclosure.title = description;
            disclosure.setAttribute('aria-expanded', String(expanded));
            disclosure.setAttribute('aria-label', description);
            disclosure.disabled = forcedOpen;
            children.hidden = !expanded;
        }
    }

    collapseAssembly.disabled = Boolean(filter) || !expandedItems.size;
    assemblyFilterStatus.hidden = !filter;
    const filterSummary = filter
        ? (filter.count ? filter.count + (filter.count === 1 ? ' match' : ' matches') : 'No matching placements')
        : '';
    if (assemblyFilterStatus.textContent !== filterSummary) assemblyFilterStatus.textContent = filterSummary;
    showAllParts.disabled = !(isolatedView?.hidden ?? hiddenItems).size;
    showAllParts.textContent = isolatedView ? 'Show isolated parts' : 'Show all';
    displayGroupsPanel.hidden = Boolean(isolatedView);
    updateDisplayGroups();
    framePart.disabled = selectionDisabled || !selectedItems.some(hasPlacementGeometry) || Boolean(modelError);
    copyReview.disabled = framePart.disabled || !savedRevision;
    const item = selected?.item;
    assemblySelection.hidden = !item && !isolatedView && !ghostRoots.length && !sectionAnchor;
    isolateSelection.disabled = !isolatedView && framePart.disabled;
    const isolateLabel = isolatedView ? 'Restore view' : 'Isolate';
    const isolateIconPath = isolatedView ? '/icons/assembly-restore.svg' : '/icons/assembly-isolate.svg';
    isolateSelection.setAttribute('aria-label', isolateLabel);
    isolateSelection.title = isolateLabel;
    if (isolateIcon.getAttribute('src') !== isolateIconPath) isolateIcon.src = isolateIconPath;
    isolateSelection.setAttribute('aria-pressed', String(Boolean(isolatedView)));
    ghostSurroundings.disabled = Boolean(isolatedView) || (!ghostRoots.length && framePart.disabled);
    ghostSurroundings.setAttribute('aria-pressed', String(ghostRoots.length > 0));
    sectionButton.disabled = !sectionAnchor && framePart.disabled;
    sectionButton.setAttribute('aria-pressed', String(Boolean(sectionAnchor)));
    sectionControls.hidden = !sectionAnchor;
    isolationStatus.hidden = !isolatedView;
    const isolatedLabels = isolatedView?.roots.map(id => assemblyRows.get(id).item.label);
    isolationStatus.textContent = isolatedLabels ? 'Isolated: ' + isolatedLabels.join(' · ') : '';
    const selectionCount = selectedItems.length;
    selectionBreadcrumb.textContent = selectionCount > 1 && item
        ? selectionCount + ' selected · ' + item.id
        : item?.id ?? '';
    selectionBreadcrumb.title = selectionCount > 1 ? selectedItems.join('\n') : item?.label ?? '';
    datumInspector.setPlacement(item?.id ?? null);
    assemblyPlacementDetails.hidden = !item;
    partOrigin.textContent = item ? 'Origin (' + item.origin_mm.join(', ') + ') mm' : '';
    updateDatumBindings(item);
    openSourcePart.hidden = !item || Boolean(item.error);
    if (item && !item.error) {
        openSourcePart.textContent = item.children ? 'Open assembly' : 'Open part';
        openSourcePart.href = '?session=' + encodeURIComponent(item.session);
    }
}

function filteredPlacements() {
    const query = assemblyFilter.value.trim().toLowerCase();
    if (!query) return null;

    const terms = query.split(/\s+/);
    const visible = new Set();
    const ancestors = new Set();
    let count = 0;
    for (const { item, partIds } of assemblyRows.values()) {
        if (isolatedView && !partIds.some(inIsolatedBranch)) continue;
        const text = (item.label + ' ' + item.id + ' ' + item.session).toLowerCase();
        if (!terms.every(term => text.includes(term))) continue;

        count += 1;
        visible.add(item.id);
        for (let separator = item.id.lastIndexOf('/'); separator !== -1; separator = item.id.lastIndexOf('/', separator - 1)) {
            const parent = item.id.slice(0, separator);
            visible.add(parent);
            ancestors.add(parent);
        }
    }

    return { visible, ancestors, count };
}

function updateDatumBindings(item) {
    const rows = [];
    if (item?.datum_axis) rows.push(['Datum axis', item.datum_axis]);
    for (const [parameter, axis] of Object.entries(item?.datum_parameters ?? {})) {
        const value = item.parameter_overrides?.[parameter];
        const description = value === undefined ? axis : axis + ' · ' + value + ' mm';
        rows.push([parameter, description]);
    }

    const content = rows.flatMap(([label, value]) => {
        const term = document.createElement('dt');
        term.textContent = label;
        const description = document.createElement('dd');
        description.textContent = value;
        return [term, description];
    });
    partDatumBindings.replaceChildren(...content);
    partDatumBindings.hidden = !rows.length;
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
        const presentationHidden = presentationHiddenItems();
        const parts = isAssembly ? assemblyItems.filter(item => item.mesh) : [{
            id: null,
            parameter_dependencies: standaloneDependencies,
            parameter_geometry: standaloneParameterGeometry,
        }];
        const matches = name => selectedParameter === null || name === selectedParameter;
        for (const part of parts) {
            if (presentationHidden.has(part.id)) continue;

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
    sourceFeatures = [];
    shown = null;
    savedRevision = null;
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
    datumInspector.setData({});
    setSectionDatums();
    setAssemblyItems(null, true);
    kinematics.setSource(null, null, []);
    if (drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();

    if (!modelError) {
        updateSectionPlane();
        model?.setMesh(null);
    }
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
        interaction?.setTarget(null);
        if (changedWorkspace && drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();
        if (changedWorkspace) closeParameters();

        shown = selected;
        savedRevision = part.revision ?? null;
        viewRevision += 1;
        partInfo.textContent = part.name + ' · ' + part.size_mm.join(' × ') + ' mm';
        partInfo.title = partInfo.textContent;
        standaloneDependencies = part.mesh ? (part.parameter_dependencies ?? []) : [];
        standaloneParameterGeometry = part.mesh ? (part.parameter_geometry ?? []) : [];
        setAssemblyItems(part.assembly_items, changedWorkspace, part.assembly_tree, part.project_key);
        const datumPlacements = new Map([...assemblyRows].map(([id, row]) => [id, row.item]));
        for (const item of assemblyItems) datumPlacements.set(item.id, item);
        datumInspector.setData(part, datumPlacements);
        datumInspector.setPlacement(primaryPlacement());
        setSectionDatums(part.datums, part.datum_contexts);

        if (!modelError) {
            updateSectionPlane();
            if (changedWorkspace) {
                setView('iso');
                model.fit();
            }

            if (part.assembly_items) {
                model.setMeshes(assemblyItems, !changedWorkspace, presentationHiddenItems(), selectedItems, ghostRoots);
            } else {
                model.setMesh(part.mesh, !changedWorkspace);
            }
        }
        kinematics.setSource(part.assembly_items ? shown : null, savedRevision, assemblyItems);
        window.dispatchEvent(new Event('atk-assets-changed'));
        if (changedWorkspace && !modelError && tabCameras.has(shown) && !pendingPlacement && pendingReview === null) {
            const saved = tabCameras.get(shown);
            ghostRoots = saved.ghost.filter(id => assemblyRows.has(id));
            setSelection(saved.selection.filter(id => assemblyRows.has(id)));
            model.restoreReviewCamera(saved.camera);
        }

        if (pendingPlacement || pendingReview !== null) {
            if (pendingPlacement) focusPlacement(pendingPlacement, pendingReview === null);
            if (pendingReview !== null) openReviewContext(pendingReview, pendingPlacement);
            pendingPlacement = null;
            pendingReview = null;
        }
        if (pendingDatum !== null) {
            if (!datumInspector.openReference(pendingDatum)) {
                showStatus('The datum in the review link is unavailable in this session.');
            }
            pendingDatum = null;
        }
        if (!modelError && part.joints?.length) {
            const labels = new Map([...assemblyRows].map(([id, row]) => [id, row.item.label]));
            interaction?.setTarget(shown, part.joints, part.pose, labels, part.revision);
        }

        drawingSvg = part.drawing_svg;
        drawingTitle.textContent = part.name + ' · Engineering drawing';
        drawingOpen.disabled = !drawingSvg;
        drawingOpen.hidden = Boolean(part.assembly_items);
        if (drawingPopover.matches(':popover-open')) setSheet(drawingSvg);

        updateParameterOverlay();
        enableCamera(!modelError);
        updateMeasurement();
        showStatus(modelError);
        if (pendingSnapshot) void manageSnapshot(restorePendingSnapshot);
    } catch (error) {
        if (!controller.signal.aborted) {
            if (pendingSnapshot) {
                pendingSnapshot = null;
                snapshotStatus.textContent = error.message;
            }
            clearPart(error.message);
        }
    } finally {
        if (pending === controller) pending = null;
    }
}

function captureViewerContext() {
    if (!shown || !savedRevision || !loadedStamp || !model || modelError || pendingSnapshot) return null;

    const bounds = isAssembly && selectedItems.length ? model.savedPlacementBounds(selectedItems) : null;
    const mode = drawingPopover.matches(':popover-open') ? 'drawing'
        : parameterOverlayOpen ? 'parameters'
        : interaction?.active ? 'interact'
        : !kinematics.panel.hidden ? 'kinematics'
        : measurement?.mode ?? 'view';
    const point = snap => snap && ({ id: snap.id ?? null, point_mm: snap.point_mm ?? null, kind: snap.kind ?? null });
    return {
        schema_version: 1,
        tool: 'atk-cad',
        session: shown,
        revision: savedRevision,
        view_revision: loadedStamp,
        kind: isAssembly ? 'assembly' : 'part',
        mode,
        last_interaction_unix_ms: lastInteraction,
        camera: model.reviewCamera(),
        placements: [...selectedItems],
        region: bounds ? { min_mm: bounds.min, max_mm: bounds.max } : null,
        hidden_placements: [...presentationHiddenItems()],
        ghosted_placements: [...ghostRoots],
        section: sectionAnchor ? {
            anchor: sectionAnchor,
            plane: sectionPlane.value,
            offset_mm: Number(sectionOffset.value),
            flip: sectionFlip.checked,
        } : null,
        measurement: {
            placement: measurement?.target?.placement ?? null,
            features: Array.from(measurement?.inspected ?? [], ([feature, selection]) => ({
                id: feature.id ?? null, kind: feature.kind ?? null, label: feature.label ?? null,
                snap: point(selection.snap), dimension: selection.dimension ?? null,
            })),
            start: point(measurement?.distanceStart),
            end: point(measurement?.distanceEnd),
        },
        pose: interaction?.pose ?? {},
        joint: interaction?.joint?.id ?? null,
        parameter: selectedParameter,
        viewport: { width: canvas.clientWidth, height: canvas.clientHeight },
    };
}

const snapshotPanel = document.querySelector('#viewer-snapshots');
const snapshotForm = document.querySelector('#viewer-snapshot-form');
const snapshotSave = snapshotForm.querySelector('button[type="submit"]');
const snapshotName = document.querySelector('#viewer-snapshot-name');
const snapshotList = document.querySelector('#viewer-snapshot-list');
const snapshotStatus = document.querySelector('#viewer-snapshot-status');
const snapshotReference = document.querySelector('#viewer-snapshot-reference');
const viewerSessionId = crypto.randomUUID();
let pendingSnapshot = null;
let publishedState = '';
let publishTime = 0;
let publishing = false;
let publishingEnabled = true;
let snapshotBusy = false;
let lastInteraction = Date.now();
for (const event of ['pointerdown', 'pointerup', 'keydown', 'wheel']) {
    window.addEventListener(event, () => { lastInteraction = Date.now(); }, { passive: true });
}

async function contextRequest(path, request) {
    const options = request ? {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(request),
    } : { cache: 'no-store' };
    const response = await fetch(path, options);
    const reply = await response.json();
    if (!response.ok || !reply.ok) throw new Error(reply.error || 'Could not access viewer context.');
    return reply.result;
}

async function publishViewerContext() {
    if (!publishingEnabled || publishing || !shown || !model || modelError) return;
    const context = captureViewerContext();
    if (!context) return;
    const state = JSON.stringify(context);
    if (publishedState === state && Date.now() - publishTime < 25000) return;

    publishing = true;
    try {
        await contextRequest('/api/viewer-context', {
            action: 'publish', id: viewerSessionId, context: { ...context, ...model.reviewVisibility() },
        });
        publishedState = state;
        publishTime = Date.now();
    } catch (error) {
        snapshotStatus.textContent = error.message;
    } finally {
        publishing = false;
    }
}

async function refreshSnapshots() {
    snapshotList.replaceChildren();
    const snapshots = await contextRequest('/api/viewer-snapshots');
    if (!snapshots.length) {
        const empty = document.createElement('li');
        empty.textContent = 'No saved snapshots';
        snapshotList.append(empty);
        return;
    }
    for (const snapshot of snapshots) {
        const row = document.createElement('li');
        const title = document.createElement('span');
        title.textContent = snapshot.name + ' · ' + snapshot.session;
        const restore = document.createElement('button');
        restore.type = 'button';
        restore.textContent = 'Restore';
        restore.setAttribute('aria-label', 'Restore ' + snapshot.name);
        restore.addEventListener('click', () => void manageSnapshot(async () => {
            pendingSnapshot = await contextRequest('/api/viewer-snapshots?id=' + snapshot.id);
            if (pendingSnapshot.context.session === shown && !modelError) restorePendingSnapshot();
            else selectWorkspace(pendingSnapshot.context.session);
        }));
        const copy = document.createElement('button');
        copy.type = 'button';
        copy.textContent = 'Copy';
        copy.setAttribute('aria-label', 'Copy reference for ' + snapshot.name);
        copy.addEventListener('click', async () => {
            const reference = 'atk-cad snapshot ' + JSON.stringify(snapshot.name) + ' [' + snapshot.id + ']';
            snapshotReference.hidden = true;
            try {
                await navigator.clipboard.writeText(reference);
                snapshotStatus.textContent = 'Reference copied.';
            } catch {
                snapshotReference.hidden = false;
                snapshotReference.value = reference;
                snapshotReference.select();
                snapshotStatus.textContent = 'Copy the selected reference.';
            }
        });
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.textContent = 'Delete';
        remove.setAttribute('aria-label', 'Delete ' + snapshot.name);
        remove.addEventListener('click', () => void manageSnapshot(async () => {
            await contextRequest('/api/viewer-context', { action: 'delete', id: snapshot.id });
            await refreshSnapshots();
            snapshotStatus.textContent = 'Snapshot deleted.';
        }));
        row.append(title, restore, copy, remove);
        snapshotList.append(row);
    }
}

async function manageSnapshot(work) {
    if (snapshotBusy) return;
    snapshotBusy = true;
    snapshotSave.disabled = true;
    try {
        await work();
    } catch (error) {
        snapshotStatus.textContent = error.message;
    } finally {
        snapshotSave.disabled = false;
        snapshotBusy = false;
    }
}

function restorePendingSnapshot() {
    if (pendingSnapshot?.context.session !== shown || !model || modelError) return;
    const { context, stale } = pendingSnapshot;
    pendingSnapshot = null;
    const camera = context.camera;
    if (!Array.isArray(camera.target_mm) || camera.target_mm.length !== 3
        || ![...camera.target_mm, camera.yaw, camera.pitch, camera.scale_mm].every(Number.isFinite)
        || camera.scale_mm <= 0 || typeof camera.perspective !== 'boolean') {
        throw new Error('The snapshot has an invalid camera.');
    }
    interaction?.close();
    kinematics.close();
    closeParameters();
    if (drawingPopover.matches(':popover-open')) drawingPopover.hidePopover();
    measurement?.setMode(null);
    isolatedView = null;
    hiddenItems.clear();
    for (const id of context.hidden_placements ?? []) {
        if (assemblyRows.has(id)) hiddenItems.add(id);
    }
    ghostRoots = (context.ghosted_placements ?? []).filter(id => assemblyRows.has(id));
    const section = context.section;
    sectionAnchor = section && !stale ? section.anchor : null;
    if (sectionAnchor) {
        sectionPlane.value = section.plane;
        sectionOffset.value = section.offset_mm;
        sectionFlip.checked = section.flip;
    }
    updateSectionPlane();
    setSelection((context.placements ?? []).filter(id => assemblyRows.has(id)));
    model.restoreReviewCamera(camera);
    markView(camera.perspective ? 'perspective' : null);
    if (context.mode === 'inspect' || context.mode === 'distance') measurement?.setMode(context.mode);
    if (context.mode === 'parameters' && !parametersOpen.hidden) {
        parametersPopover.showPopover();
        selectParameter(context.parameter);
    }
    if (context.mode === 'drawing' && !drawingOpen.disabled) drawingPopover.showPopover();
    if (context.mode === 'kinematics' && isAssembly) void kinematics.show();
    if (!stale && context.mode === 'interact' && interaction?.joints.size) {
        interaction.open(context.joint, context.pose);
    }
    snapshotStatus.textContent = stale
        ? 'Model changed since capture. Restored the camera and matching placements.'
        : 'Snapshot restored.';
}

snapshotPanel.addEventListener('toggle', () => {
    if (snapshotPanel.matches(':popover-open')) {
        snapshotReference.hidden = true;
        void manageSnapshot(refreshSnapshots);
    }
});
snapshotForm.addEventListener('submit', event => {
    event.preventDefault();
    void manageSnapshot(async () => {
        const context = captureViewerContext();
        if (!context) throw new Error('Open a saved model before capturing a snapshot.');
        const snapshot = await contextRequest('/api/viewer-context', {
            action: 'save', id: crypto.randomUUID(), name: snapshotName.value,
            context: { ...context, ...model.reviewVisibility() },
        });
        snapshotForm.reset();
        await refreshSnapshots();
        snapshotStatus.textContent = 'Saved ' + snapshot.name + '.';
    });
});
window.addEventListener('pagehide', () => {
    publishingEnabled = false;
    void fetch('/api/viewer-context', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: 'unpublish', id: viewerSessionId }),
        keepalive: true,
    }).catch(() => {});
});
window.addEventListener('pageshow', () => {
    publishingEnabled = true;
    publishTime = 0;
});
setInterval(() => void publishViewerContext(), 600);

void refresh();
if (initialLocation.searchParams.get('view_snapshots') === '1') snapshotPanel.showPopover();
setInterval(() => {
    if (!document.hidden && !pending && !workspacePicker.open) void refresh();
}, 1800);
document.addEventListener('visibilitychange', () => {
    if (!document.hidden && !workspacePicker.open) void refresh();
});
