'use strict';
// Tree views: what `window.createTreeView` and `window.registerTreeDataProvider` give an extension.
//
// The editor draws the trees and asks for their parts as they come on screen (`tree.children`). It knows an element by a
// handle: a path made of the labels (or the `id`s) from the root to it, so an element keeps its handle, and with it whether
// it is open, when the tree is built again. The elements themselves, and the arguments of their commands, never leave here.

module.exports = function createTrees(host, { Disposable, EventEmitter, Uri, ThemeIcon, enums, execute }) {
  const ROOT = '';
  const REFRESH_DELAY_MS = 20;
  const trees = new Map(); // view id -> Tree

  const plain = (text) => (text === undefined || text === null ? undefined : typeof text === 'string' ? text : typeof text.value === 'string' ? text.value : undefined);
  const fileOf = (uri) => (typeof uri === 'string' ? uri : uri && uri.scheme === 'file' ? uri.fsPath : undefined);

  function wireIcon(item) {
    const icon = item.iconPath;
    if (icon instanceof ThemeIcon) return { codicon: icon.id, color: icon.color && icon.color.id };
    if (icon) {
      const light = fileOf(icon.light || icon);
      const dark = fileOf(icon.dark || icon);
      return light || dark ? { light: light || dark, dark: dark || light } : undefined;
    }
    // Without an icon of its own, something that stands for a file looks like it.
    return item.resourceUri ? { codicon: item.collapsibleState ? 'folder' : 'file' } : undefined;
  }

  function labelOf(item) {
    const label = item.label && typeof item.label === 'object' ? item.label.label : item.label;
    if (label !== undefined && label !== null && label !== '') return String(label);
    return item.resourceUri ? item.resourceUri.path.split('/').filter(Boolean).pop() || '' : '';
  }

  class Tree {
    constructor(id, options) {
      this.id = id;
      this.provider = options.treeDataProvider;
      this.options = options;
      this.root = { children: undefined };
      this.nodes = new Map(); // handle -> { element, item, parent, children }
      this.handles = new Map(); // element -> handle
      this.loads = new Map(); // handle of a parent -> the latest load of its children
      this.changed = new Set();
      this.changedAll = false;
      this.shown = { title: undefined, description: undefined, message: undefined, badge: undefined };
      this.events = {};
      for (const name of ['expand', 'collapse', 'selection', 'visibility', 'checkbox', 'active']) this.events[name] = new EventEmitter();
      this.selection = [];
      this.visible = false;
      const event = this.provider.onDidChangeTreeData;
      this.listening = typeof event === 'function' ? event.call(this.provider, (element) => this.refresh(element)) : undefined;
    }

    announce(method) {
      const { title, description, message, badge } = this.shown;
      host.send(method, { view: this.id, title, description, message: plain(message), badge: badge && badge.value > 0 ? { value: badge.value, tooltip: badge.tooltip } : undefined, showCollapseAll: !!this.options.showCollapseAll });
    }

    /** Several changes that come at once (an extension fires one for each file, say) are told as one. */
    refresh(element) {
      if (element === undefined || element === null) this.changedAll = true;
      else for (const e of Array.isArray(element) ? element : [element]) this.changed.add(e);
      if (!this.timer) this.timer = setTimeout(() => this.tellChanges(), REFRESH_DELAY_MS);
    }

    async tellChanges() {
      this.timer = undefined;
      const all = this.changedAll;
      const elements = [...this.changed];
      this.changedAll = false;
      this.changed.clear();
      if (all) {
        host.send('tree.changed', { view: this.id, all: true });
        return;
      }
      const items = [];
      for (const element of elements) {
        // One that was never shown will be asked for when it is.
        const handle = this.handles.get(element);
        const node = handle !== undefined && this.nodes.get(handle);
        if (!node) continue;
        try {
          node.item = await this.provider.getTreeItem(element);
          items.push(this.wire(handle, node.item));
        } catch (error) {
          host.log('warn', `${this.id}: getTreeItem failed: ${error && error.message || error}`);
        }
      }
      if (items.length) host.send('tree.changed', { view: this.id, items });
    }

    wire(handle, item) {
      const uri = item.resourceUri;
      const checkbox = item.checkboxState && typeof item.checkboxState === 'object' ? item.checkboxState.state : item.checkboxState;
      const description = item.description === true ? (uri ? uri.path.split('/').slice(0, -1).pop() : undefined) : item.description;
      return {
        handle,
        label: labelOf(item),
        description: description ? String(description) : undefined,
        tooltip: plain(item.tooltip),
        icon: wireIcon(item),
        path: uri && uri.scheme === 'file' ? uri.fsPath : undefined,
        collapsible: item.collapsibleState || 0,
        context: item.contextValue,
        // A command may only be known once it is asked for.
        runs: !!item.command || (!item.collapsibleState && typeof this.provider.resolveTreeItem === 'function'),
        checkbox: checkbox === undefined ? undefined : checkbox === enums.TreeItemCheckboxState.Checked,
      };
    }

    /** The children of the element with this handle, as the editor draws them. */
    async children(parent) {
      let load = this.load(parent);
      this.loads.set(parent, load);
      for (;;) {
        await load.catch(() => {});
        // An answer that was overtaken by a later request must not put old elements back.
        const latest = this.loads.get(parent) || load;
        if (latest === load) return this.keep(parent, await load);
        load = latest;
      }
    }

    async load(parent) {
      const node = parent === ROOT ? undefined : this.nodes.get(parent);
      if (parent !== ROOT && !node) return [];
      const elements = (await this.provider.getChildren(node && node.element)) || [];
      const items = await Promise.all([...elements].filter((e) => e !== undefined && e !== null).map(async (element) => {
        try {
          const item = await this.provider.getTreeItem(element);
          return item && { element, item };
        } catch (error) {
          host.log('warn', `${this.id}: getTreeItem failed: ${error && error.message || error}`);
          return undefined;
        }
      }));
      return items.filter(Boolean);
    }

    keep(parent, found) {
      const taken = new Set();
      const children = [];
      const nodes = [];
      for (const { element, item } of found) {
        const base = item.id ? `#${item.id}` : `${parent}/${labelOf(item)}`;
        let handle = base;
        for (let n = 2; taken.has(handle); n++) handle = `${base}:${n}`;
        taken.add(handle);
        children.push(handle);
        nodes.push({ handle, element, item });
      }
      const owner = parent === ROOT ? this.root : this.nodes.get(parent);
      if (!owner) return [];
      for (const old of owner.children || []) if (!taken.has(old)) this.forget(old);
      owner.children = children;
      return nodes.map(({ handle, element, item }) => {
        const before = this.nodes.get(handle);
        if (before && before.element !== element && this.handles.get(before.element) === handle) this.handles.delete(before.element);
        this.nodes.set(handle, { element, item, parent, children: before && before.children });
        this.handles.set(element, handle);
        return this.wire(handle, item);
      });
    }

    forget(handle) {
      const node = this.nodes.get(handle);
      if (!node) return;
      this.nodes.delete(handle);
      this.loads.delete(handle);
      if (this.handles.get(node.element) === handle) this.handles.delete(node.element);
      for (const child of node.children || []) this.forget(child);
    }

    elementOf(handle) {
      const node = this.nodes.get(handle);
      return node && node.element;
    }

    async reveal(element, options) {
      const { select = true, focus = false, expand = false } = options || {};
      // The elements from the root down to this one.
      const chain = [];
      for (let e = element; e !== undefined && e !== null; ) {
        chain.unshift(e);
        const node = this.nodes.get(this.handles.get(e));
        if (node) e = node.parent === ROOT ? undefined : this.elementOf(node.parent);
        else if (typeof this.provider.getParent === 'function') e = await this.provider.getParent(e);
        else throw new Error('the tree data provider needs getParent to reveal an element that is not shown yet');
      }
      const path = [];
      let parent = ROOT;
      for (const e of chain) {
        if (!this.handles.has(e)) await this.children(parent);
        const handle = this.handles.get(e);
        if (handle === undefined) throw new Error('the element to reveal is not in the tree');
        path.push(handle);
        parent = handle;
      }
      host.send('tree.reveal', { view: this.id, path, select, focus, expand: !!expand });
    }

    async run(handle) {
      const node = this.nodes.get(handle);
      if (!node) return undefined;
      let { item } = node;
      if (!item.command && typeof this.provider.resolveTreeItem === 'function') item = (await this.provider.resolveTreeItem(item, node.element, { isCancellationRequested: false })) || item;
      return item.command ? execute(item.command.command, ...(item.command.arguments || [])) : undefined;
    }

    dispose() {
      if (trees.get(this.id) !== this) return;
      trees.delete(this.id);
      clearTimeout(this.timer);
      if (this.listening && this.listening.dispose) this.listening.dispose();
      host.send('tree.disposed', { view: this.id });
    }
  }

  function createTreeView(id, options) {
    if (!options || !options.treeDataProvider) throw new Error('Options with treeDataProvider is mandatory');
    if (trees.has(id)) trees.get(id).dispose();
    const tree = new Tree(id, options);
    trees.set(id, tree);
    tree.announce('tree.registered');
    const view = {
      onDidExpandElement: tree.events.expand.event,
      onDidCollapseElement: tree.events.collapse.event,
      onDidChangeSelection: tree.events.selection.event,
      onDidChangeVisibility: tree.events.visibility.event,
      onDidChangeCheckboxState: tree.events.checkbox.event,
      onDidChangeActiveItem: tree.events.active.event,
      get selection() { return tree.selection; },
      get activeItem() { return tree.selection[0]; },
      get visible() { return tree.visible; },
      reveal: (element, revealOptions) => tree.reveal(element, revealOptions),
      dispose: () => tree.dispose(),
    };
    for (const name of Object.keys(tree.shown)) {
      Object.defineProperty(view, name, { enumerable: true, get: () => tree.shown[name], set: (value) => { tree.shown[name] = value; tree.announce('tree.updated'); } });
    }
    return view;
  }

  function found(p) {
    const tree = trees.get(p.view);
    if (!tree) throw new Error(`there is no tree for the view ${p.view}`);
    return tree;
  }

  const handlers = {
    'tree.children': (p) => found(p).children(p.item || ROOT),
    'tree.run': (p) => found(p).run(p.item).then(() => null),
    /** A command from a menu or a button of the element, which gets the element. */
    'tree.action': async (p) => {
      const tree = found(p);
      const element = tree.elementOf(p.item);
      await execute(p.command, element, tree.options.canSelectMany ? [element] : undefined);
      return null;
    },
    'tree.visible': (p) => {
      const tree = trees.get(p.view);
      if (!tree || tree.visible === p.visible) return;
      tree.visible = p.visible;
      tree.events.visibility.fire({ visible: p.visible });
    },
    'tree.expanded': (p) => {
      const tree = trees.get(p.view);
      const element = tree && tree.elementOf(p.item);
      if (element !== undefined) tree.events[p.expanded ? 'expand' : 'collapse'].fire({ element });
    },
    'tree.selected': (p) => {
      const tree = trees.get(p.view);
      const element = tree && tree.elementOf(p.item);
      if (element === undefined) return;
      tree.selection = [element];
      tree.events.selection.fire({ selection: tree.selection });
      tree.events.active.fire({ activeItem: element });
    },
    'tree.checked': (p) => {
      const tree = trees.get(p.view);
      const node = tree && tree.nodes.get(p.item);
      if (!node) return;
      const state = p.checked ? enums.TreeItemCheckboxState.Checked : enums.TreeItemCheckboxState.Unchecked;
      const now = node.item.checkboxState;
      node.item.checkboxState = now && typeof now === 'object' ? { ...now, state } : state;
      tree.events.checkbox.fire({ items: [[node.element, state]] });
    },
  };

  return {
    createTreeView,
    registerTreeDataProvider(id, treeDataProvider) {
      const view = createTreeView(id, { treeDataProvider });
      return new Disposable(() => view.dispose());
    },
    handlers,
  };
};
