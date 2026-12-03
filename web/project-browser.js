const UNFILED = '/';
const TRASH = '//';
const ASSEMBLIES = '///';
// Match the CAD assembly validation limits for qualified browser paths.
const MAX_NESTED_DEPTH = 32;
const MAX_EXPANDED_ITEMS = 512;
const sameSession = (left, right) => left?.toLowerCase() === right?.toLowerCase();

export class ProjectBrowser {
    constructor(dialog, openAsset) {
        this.dialog = dialog;
        this.openAsset = openAsset;
        this.search = dialog.querySelector('#workspace-search');
        this.results = dialog.querySelector('#workspace-results');
        this.empty = dialog.querySelector('#workspace-empty');
        this.kind = dialog.querySelector('#library-kind');
        this.folderList = dialog.querySelector('#library-folders');
        this.folderSelect = dialog.querySelector('#library-folder-select');
        this.folderIcon = dialog.querySelector('#library-folder-icon');
        this.breadcrumbs = dialog.querySelector('.library-breadcrumbs');
        this.folderEditor = dialog.querySelector('.library-folder-editor');
        this.folderInput = dialog.querySelector('#library-folder-input');
        this.folderOptions = dialog.querySelector('#library-folder-options');
        this.moveButton = dialog.querySelector('#library-move');
        this.trashButton = dialog.querySelector('#library-trash');
        this.message = dialog.querySelector('#library-message');
        this.count = dialog.querySelector('#library-count');
        this.openButton = dialog.querySelector('#library-open');
        this.layouts = [...dialog.querySelectorAll('[data-layout]')].filter(element => element.tagName === 'BUTTON');
        this.details = dialog.querySelector('.library-details');
        this.detailImage = this.details.querySelector('img');
        this.detailName = this.details.querySelector('.library-detail-name');
        this.detailId = this.details.querySelector('.library-detail-id');
        this.detailDimensions = document.createElement('p');
        this.detailDimensions.className = 'library-detail-id library-dimensions';
        this.detailId.after(this.detailDimensions);
        this.uses = this.details.querySelector('.library-uses');
        this.assets = [];
        this.trash = [];
        this.matches = [];
        this.highlighted = -1;
        this.current = null;
        this.currentUses = new Map();
        this.folder = ASSEMBLIES;
        this.layout = 'grid';
        this.managing = false;
        this.request = null;
        this.dimensionRequests = new Map();
        this.dimensionAbort = new AbortController();
        this.observer = new IntersectionObserver(entries => {
            for (const { target, isIntersecting } of entries) {
                if (!isIntersecting) continue;
                if (target.dataset.source) target.src = target.dataset.source;
                else void this.showDimensions(target, target.dataset.workspace);
                this.observer.unobserve(target);
            }
        }, { root: this.results, rootMargin: '96px' });

        dialog.querySelector('#library-close').addEventListener('click', () => dialog.close());
        dialog.addEventListener('click', event => {
            if (event.target === dialog) {
                const bounds = dialog.getBoundingClientRect();
                if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) dialog.close();
            }
        });
        dialog.addEventListener('close', () => {
            if (dialog.open) return;
            this.request?.abort();
            this.dimensionAbort.abort();
            this.observer.disconnect();
        });
        this.search.addEventListener('input', () => this.render());
        this.search.addEventListener('keydown', event => this.navigate(event));
        this.kind.addEventListener('change', () => this.render());
        this.folderSelect.addEventListener('change', () => this.selectFolder(this.folderSelect.value));
        this.openButton.addEventListener('click', () => this.openSelected());
        dialog.querySelector('#library-folder-form').addEventListener('submit', event => {
            event.preventDefault();
            void this.manage('set_folder', this.folderInput.value);
        });
        this.trashButton.addEventListener('click', () => {
            const asset = this.matches[this.highlighted];
            if (!asset || this.managing || !window.confirm('Move “' + asset.name + '” to Trash?')) return;
            void this.manage('trash_workspace');
        });
        for (const button of this.layouts) {
            button.addEventListener('click', () => {
                this.layout = button.dataset.layout;
                for (const control of this.layouts) control.setAttribute('aria-pressed', String(control === button));
                this.render(this.matches[this.highlighted]?.session);
            });
        }
        this.updateFolders();
    }

    async open(current) {
        if (this.dialog.open) {
            this.search.focus();
            return;
        }

        this.search.value = '';
        this.kind.value = '';
        this.current = current;
        this.currentUses = this.collectCurrentPlacements();
        this.folder = ASSEMBLIES;
        this.dimensionAbort.abort();
        this.dimensionRequests.clear();
        this.dimensionAbort = new AbortController();
        this.markFolder();
        this.dialog.showModal();
        this.showMessage();
        this.render(current, this.assets.length ? undefined : 'Loading project…');
        this.search.focus();
        await this.refreshCatalog(current);
    }

    async refreshCatalog(current) {
        const request = new AbortController();
        this.request?.abort();
        this.request = request;
        try {
            const response = await fetch('/api/library', { signal: request.signal });
            if (!response.ok) throw new Error('Could not read the project library.');
            const { assets, trash = [] } = await response.json();
            if (request.signal.aborted) return;

            const selection = current ?? this.matches[this.highlighted]?.session;
            this.assets = assets.sort((a, b) => a.name.localeCompare(b.name) || a.session.localeCompare(b.session));
            this.trash = trash.sort((a, b) => a.name.localeCompare(b.name) || a.session.localeCompare(b.session));
            this.currentUses = this.collectCurrentPlacements();
            this.updateFolders();
            this.render(selection);
        } catch (error) {
            if (!request.signal.aborted) this.render(current, error.message);
        } finally {
            if (this.request === request) this.request = null;
        }
    }

    updateFolders() {
        const structure = new Map();
        for (const asset of this.assets) {
            if (!asset.folder) continue;
            let children = structure;
            for (const name of asset.folder.split('/')) {
                if (!children.has(name)) children.set(name, new Map());
                children = children.get(name);
            }
        }

        const folders = [];
        const visit = (children, parent, depth) => {
            for (const name of [...children.keys()].sort((a, b) => a.localeCompare(b))) {
                const path = parent ? parent + '/' + name : name;
                folders.push({ name, path, depth });
                visit(children.get(name), path, depth + 1);
            }
        };
        visit(structure, '', 0);
        if (![ASSEMBLIES, '', UNFILED, TRASH].includes(this.folder) && !folders.some(folder => folder.path === this.folder)) {
            this.folder = '';
        }
        const entries = [
            {name:'Assemblies', path:ASSEMBLIES, depth:0},
            {name:'All models', path:'', depth:0},
            ...folders,
            {name:'Unfiled', path:UNFILED, depth:0},
            {name:'Trash', path:TRASH, depth:0},
        ];
        this.folderList.replaceChildren(...entries.map(entry => this.folderButton(entry)));
        this.folderSelect.replaceChildren(...entries.map(({ name, path, depth }) => new Option('　'.repeat(depth) + name, path)));
        this.folderOptions.replaceChildren(...folders.map(({ path }) => new Option(path)));
        this.markFolder();
    }

    folderButton({ name, path, depth }) {
        const button = document.createElement('button');
        button.type = 'button';
        button.dataset.folder = path;
        button.style.setProperty('--folder-indent', Math.min(depth, 5) * 11 + 'px');
        button.title = path && ![ASSEMBLIES, UNFILED, TRASH].includes(path) ? path : name;
        const label = document.createElement('span');
        label.textContent = name;
        if (path && path !== ASSEMBLIES) button.append(this.folderIcon.content.cloneNode(true));
        button.append(label);
        button.addEventListener('click', () => this.selectFolder(path));
        return button;
    }

    markFolder() {
        this.folderSelect.value = this.folder;
        for (const button of this.folderList.children) {
            button.setAttribute('aria-pressed', String(button.dataset.folder === this.folder));
        }
        let names = [];
        if (this.folder === ASSEMBLIES) names = [];
        else if (this.folder === UNFILED) names = ['Unfiled'];
        else if (this.folder === TRASH) names = ['Trash'];
        else if (this.folder) names = this.folder.split('/');

        const crumbs = [this.folder === ASSEMBLIES ? 'Current and top-level assemblies' : 'All models', ...names].map((name, index) => {
            const last = index === names.length;
            const crumb = document.createElement(last ? 'span' : 'button');
            crumb.textContent = name;
            if (last) {
                crumb.setAttribute('aria-current', 'location');
            } else {
                const path = names.slice(0, index).join('/');
                crumb.type = 'button';
                crumb.addEventListener('click', () => this.selectFolder(path));
            }
            return crumb;
        });
        this.breadcrumbs.replaceChildren(...crumbs);
    }

    selectFolder(folder) {
        this.folder = folder;
        this.markFolder();
        this.showMessage();
        this.render();
    }

    inFolder(asset) {
        if (!this.folder || [ASSEMBLIES, TRASH].includes(this.folder)) return true;
        if (this.folder === UNFILED) return !asset.folder;
        return asset.folder === this.folder || asset.folder?.startsWith(this.folder + '/');
    }

    render(preferred, message = null) {
        const terms = this.search.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
        const kind = this.kind.value;
        const trashed = this.folder === TRASH;
        const assemblyOverview = this.folder === ASSEMBLIES && !terms.length && !kind;
        for (const layout of this.layouts) layout.disabled = trashed;
        const matches = [];
        const candidates = trashed ? this.trash : this.assets;
        const topLevel = candidates.filter(asset => asset.kind === 'assembly' && !asset.used_in?.length);
        const assemblyScope = topLevel.length
            ? topLevel
            : candidates.filter(asset => asset.kind === 'assembly');
        for (const asset of candidates) {
            if (kind && asset.kind !== kind) continue;
            if (!this.inFolder(asset)) continue;
            const isCurrent = sameSession(asset.session, this.current);
            if (assemblyOverview && !isCurrent && !assemblyScope.includes(asset)) continue;
            const ranks = terms.map(term => Math.min(matchRank(term, asset.name), matchRank(term, asset.session)));
            if (ranks.some(rank => !Number.isFinite(rank))) continue;
            const rank = assemblyOverview && isCurrent ? -1 : ranks.reduce((total, value) => total + value, 0);
            matches.push({ asset, rank });
        }
        this.matches = matches.sort((a, b) => a.rank - b.rank).map(match => match.asset);
        this.results.dataset.layout = trashed ? 'list' : this.layout;
        const grid = this.results.dataset.layout === 'grid';
        this.observer.disconnect();
        const names = new Map();
        for (const asset of this.matches) {
            const name = asset.name.toLowerCase();
            names.set(name, (names.get(name) ?? 0) + 1);
        }
        this.results.replaceChildren(...this.matches.map((asset, index) => {
            const repeatedName = names.get(asset.name.toLowerCase()) > 1;
            return this.buildOption(asset, index, grid, !trashed && repeatedName);
        }));
        this.results.scrollTop = 0;
        const count = this.matches.length;
        const countLabel = count === 1 ? '1 model' : count + ' models';
        this.count.textContent = message && count ? countLabel + ' · ' + message : countLabel;
        this.empty.hidden = count !== 0;
        const noModels = this.assets.length ? 'No matching models.' : 'No saved models in this project.';
        const empty = trashed && !this.trash.length ? 'Trash is empty.' : noModels;
        this.empty.textContent = message ?? empty;
        this.openButton.textContent = trashed ? 'Restore workspace' : 'Open model';
        const index = this.matches.findIndex(asset => sameSession(asset.session, preferred));
        this.highlight(Math.max(index, 0));
    }

    buildOption(asset, index, grid, showDimensions) {
        const option = document.createElement('div');
        option.id = 'workspace-option-' + index;
        option.setAttribute('role', 'option');
        option.setAttribute('aria-selected', 'false');
        if (grid) {
            const preview = document.createElement('div');
            preview.className = 'library-preview';
            if (asset.thumbnail) {
                const image = document.createElement('img');
                image.alt = '';
                image.width = 240;
                image.height = 152;
                image.dataset.source = asset.thumbnail;
                preview.append(image);
                this.observer.observe(image);
            }
            option.append(preview);
        }

        const copy = document.createElement('div');
        copy.className = 'library-card-copy';
        const name = document.createElement('strong');
        name.textContent = asset.name;
        const id = document.createElement('span');
        id.className = 'library-card-id';
        id.textContent = asset.session;
        const kind = document.createElement('span');
        kind.className = 'library-card-kind';
        const kindLabel = asset.kind === 'assembly' ? 'Assembly' : 'Part';
        kind.textContent = sameSession(asset.session, this.current) ? 'Current · ' + kindLabel : kindLabel;
        copy.append(name, id, kind);
        if (showDimensions) {
            const dimensions = document.createElement('span');
            dimensions.className = 'library-card-id library-dimensions';
            dimensions.dataset.workspace = asset.session;
            dimensions.textContent = '…';
            copy.append(dimensions);
            this.observer.observe(dimensions);
        }
        option.append(copy);
        option.addEventListener('click', () => this.highlight(index, false));
        option.addEventListener('dblclick', () => this.openSelected());
        return option;
    }

    highlight(index, scroll = true) {
        const previous = this.results.children[this.highlighted];
        if (previous) previous.setAttribute('aria-selected', 'false');
        const asset = this.matches[index];
        this.highlighted = asset ? index : -1;
        this.details.hidden = !asset;
        this.updateActions(asset);
        this.search.removeAttribute('aria-activedescendant');
        if (!asset) return;

        const option = this.results.children[index];
        option.setAttribute('aria-selected', 'true');
        this.search.setAttribute('aria-activedescendant', option.id);
        if (scroll) option.scrollIntoView({ block: 'nearest' });
        this.detailName.textContent = asset.name;
        this.detailId.textContent = asset.session;
        this.detailDimensions.hidden = true;
        this.detailDimensions.dataset.workspace = asset.session;
        if (this.folder !== TRASH) void this.showDimensions(this.detailDimensions, asset.session);
        this.folderInput.value = asset.folder ?? '';
        this.folderEditor.open = false;
        if (asset.thumbnail) {
            if (this.detailImage.getAttribute('src') !== asset.thumbnail) this.detailImage.src = asset.thumbnail;
        } else {
            this.detailImage.removeAttribute('src');
        }
        if (this.folder !== TRASH) this.openButton.textContent = asset.kind === 'assembly' ? 'Open assembly' : 'Open part';
        this.uses.replaceChildren(...this.placementRows(asset));
    }

    updateActions(asset) {
        const trashed = this.folder === TRASH;
        this.details.dataset.trashed = String(trashed);
        this.openButton.disabled = !asset || this.managing;
        this.moveButton.disabled = !asset || this.managing;
        const referenced = Boolean(asset?.used_in?.length);
        this.trashButton.disabled = !asset || referenced || this.managing;
        this.trashButton.title = referenced ? 'Remove its assembly placements before moving this model to Trash.' : '';
    }

    showMessage(message = '', error = false) {
        this.message.textContent = message;
        this.message.hidden = !message;
        this.message.dataset.error = String(error);
    }

    async manage(action, folder) {
        const asset = this.matches[this.highlighted];
        if (!asset || this.managing) return;

        this.managing = true;
        this.updateActions(asset);
        this.showMessage();
        try {
            const response = await fetch('/api/library/manage', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ action, session: asset.session, folder }),
            });
            const reply = await response.json();
            if (!response.ok || !reply.ok) throw new Error(reply.error || 'Could not update this workspace.');

            if (action === 'set_folder') this.folder = reply.result.folder ?? UNFILED;
            if (this.dialog.open) await this.refreshCatalog(asset.session);
            const notice = {
                set_folder: 'Folder updated.',
                trash_workspace: 'Workspace moved to Trash.',
                restore_workspace: 'Workspace restored.',
            };
            this.showMessage(notice[action]);
        } catch (error) {
            this.showMessage(error.message, true);
        } finally {
            this.managing = false;
            this.updateActions(this.matches[this.highlighted]);
        }
    }

    placementRows(asset) {
        if (!asset.used_in?.length) {
            const empty = document.createElement('li');
            empty.textContent = 'No assembly placements';
            return [empty];
        }
        const contextual = this.currentUses.get(asset.session.toLowerCase()) ?? [];
        const direct = asset.used_in.filter(placement => !contextual.some(use =>
            sameSession(use.session, placement.session) && use.item === placement.item));
        const placements = [...contextual, ...direct];
        return placements.map(placement => {
            const row = document.createElement('li');
            const button = document.createElement('button');
            button.type = 'button';
            const label = document.createElement('span');
            const path = document.createElement('small');
            label.textContent = placement.name + ' / ' + (placement.label || placement.item);
            path.textContent = placement.item;
            button.append(label, path);
            button.title = 'Open placement in ' + placement.name;
            button.addEventListener('click', () => this.openAsset(placement.session, placement.item));
            row.append(button);
            return row;
        });
    }

    collectCurrentPlacements() {
        const result = new Map();
        const current = this.assets.find(asset => sameSession(asset.session, this.current));
        if (current?.kind !== 'assembly') return result;

        const children = new Map();
        for (const asset of this.assets) {
            for (const placement of asset.used_in ?? []) {
                const parent = placement.session.toLowerCase();
                if (!children.has(parent)) children.set(parent, []);
                children.get(parent).push({ asset, placement });
            }
        }

        let remaining = MAX_EXPANDED_ITEMS;
        const visit = (assembly, path, ancestors) => {
            for (const { asset, placement } of children.get(assembly) ?? []) {
                const key = asset.session.toLowerCase();
                if (ancestors.has(key) || ancestors.size >= MAX_NESTED_DEPTH || remaining === 0) return false;

                remaining -= 1;

                const item = path ? path + '/' + placement.item : placement.item;
                if (!result.has(key)) result.set(key, []);
                result.get(key).push({ session: current.session, name: current.name, item, label: placement.label });
                if (asset.kind === 'assembly' && !visit(key, item, new Set([...ancestors, key]))) return false;
            }
            return true;
        };
        const root = current.session.toLowerCase();
        return visit(root, '', new Set([root])) ? result : new Map();
    }

    async showDimensions(element, session) {
        const signal = this.dimensionAbort.signal;
        if (!this.dimensionRequests.has(session)) {
            const query = new URLSearchParams({ session });
            const request = fetch('/api/view?' + query, { signal })
                .then(response => response.ok ? response.json() : null)
                .then(view => view?.size_mm)
                .catch(() => undefined);
            this.dimensionRequests.set(session, request);
        }
        const dimensions = await this.dimensionRequests.get(session);
        if (signal.aborted || !element.isConnected || element.dataset.workspace !== session) return;
        if (!Array.isArray(dimensions) || dimensions.length !== 3 || !dimensions.every(Number.isFinite)) {
            element.hidden = true;
            return;
        }

        element.hidden = false;
        element.textContent = dimensions.map(value => Number(value.toFixed(3))).join(' × ') + ' mm';
    }

    openSelected() {
        const asset = this.matches[this.highlighted];
        if (!asset || this.managing) return;
        if (this.folder === TRASH) {
            void this.manage('restore_workspace');
        } else {
            this.openAsset(asset.session);
        }
    }

    navigate(event) {
        if (event.isComposing) return;

        if (event.key === 'Enter') {
            event.preventDefault();
            this.openSelected();
        } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            if (!this.matches.length) return;
            event.preventDefault();
            const direction = event.key === 'ArrowDown' ? 1 : -1;
            const length = this.matches.length;
            this.highlight((this.highlighted + direction + length) % length);
        }
    }
}

function matchRank(term, value) {
    const text = value.toLowerCase();
    const position = text.indexOf(term);
    if (position !== -1) return position / (text.length + 1);

    let found = 0;
    let start = 0;
    for (const [index, character] of [...text].entries()) {
        if (character !== term[found]) continue;
        if (found === 0) start = index;
        found += 1;
        if (found === term.length) return 1 + (index - start) / (text.length + 1);
    }
    return Infinity;
}
