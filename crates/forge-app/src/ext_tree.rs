//! The views extensions add: which there are, what is in their trees, and what a click or a key does in them. The trees
//! belong to the extension host (`trees.js`), which is asked for the children of an element when they come on screen.
//! Drawing is in `ext_tree_view.rs`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use forge_ext_host::host::ActivationEvent;
use forge_ext_host::views::{Contributed, View};
use forge_ext_host::when;
use gpui::{Context, Keystroke, Pixels, Point, ScrollStrategy, UniformListScrollHandle};
use serde_json::{json, Value};

use crate::context_menu::{ContextMenu, MenuAction, MenuEntry};
use crate::host_support::{strip_codicons, Pending};
use crate::workspace::{Focus, Item, ItemAction, SidebarView, Workspace};

/// The parent of the first level.
const ROOT: &str = "";
/// Containers whose views go below what Bracer itself shows there.
pub(crate) const SHARED: [(&str, SidebarView); 2] = [("explorer", SidebarView::Explorer), ("scm", SidebarView::Git)];

/// The views of the installed extensions, and how the user left them.
#[derive(Default)]
pub(crate) struct ExtViews {
    pub contributed: Contributed,
    /// The container in the side bar.
    pub container: String,
    /// Views opened or closed by hand.
    pub open: std::collections::BTreeMap<String, bool>,
    /// The view the keyboard is in.
    pub focused: String,
    /// Settings as `when` clauses see them, by their full names.
    config: serde_json::Map<String, Value>,
    /// Views whose extension was asked to start.
    asked: HashSet<String>,
}

impl ExtViews {
    pub fn with_open(open: std::collections::BTreeMap<String, bool>) -> Self {
        Self { open, ..Self::default() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NodeIcon {
    /// The name of a Codicon, and of a theme colour.
    Codicon(String, Option<String>),
    Files { light: PathBuf, dark: PathBuf },
}

/// An entry of a menu that applies now.
pub(crate) struct MenuCommand {
    pub group: String,
    pub command: String,
    pub title: String,
    /// It can be chosen.
    pub enabled: bool,
}

/// An element of a tree.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    pub handle: String,
    pub label: String,
    pub description: String,
    pub tooltip: Option<String>,
    pub icon: Option<NodeIcon>,
    /// The file it stands for.
    pub path: Option<PathBuf>,
    /// 0 has no children, 1 begins closed, 2 begins open.
    collapsible: u64,
    /// The `viewItem` of `when` clauses.
    pub context: String,
    /// A click runs a command.
    runs: bool,
    pub checkbox: Option<bool>,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

impl Node {
    fn from_wire(value: &Value) -> Option<Self> {
        let icon = value.get("icon").and_then(|icon| match text(icon, "codicon") {
            Some(name) => Some(NodeIcon::Codicon(name, text(icon, "color"))),
            None => Some(NodeIcon::Files { light: text(icon, "light")?.into(), dark: text(icon, "dark")?.into() }),
        });
        Some(Self {
            handle: text(value, "handle")?,
            // One line, whatever the extension put in it.
            label: strip_codicons(value.get("label")?.as_str()?),
            description: strip_codicons(&text(value, "description").unwrap_or_default()),
            tooltip: text(value, "tooltip"),
            icon,
            path: text(value, "path").map(PathBuf::from),
            collapsible: value.get("collapsible").and_then(Value::as_u64).unwrap_or(0),
            context: text(value, "context").unwrap_or_default(),
            runs: value.get("runs").and_then(Value::as_bool).unwrap_or(false),
            checkbox: value.get("checkbox").and_then(Value::as_bool),
        })
    }

    pub fn has_children(&self) -> bool {
        self.collapsible > 0
    }
}

/// What an extension shows in one view.
#[derive(Default)]
pub(crate) struct Tree {
    pub title: Option<String>,
    pub description: Option<String>,
    pub message: Option<String>,
    pub badge: Option<(u64, Option<String>)>,
    pub collapse_all: bool,
    nodes: HashMap<String, Node>,
    children: HashMap<String, Vec<String>>,
    open: HashMap<String, bool>,
    /// Elements whose children are what the extension has now. Others are shown until the new ones come.
    fresh: HashSet<String>,
    /// Elements whose children were asked for, and the `epoch` at that time.
    loading: HashMap<String, u64>,
    /// Goes up with each change, so that an answer from before it is known to be old.
    epoch: u64,
    pub error: Option<String>,
    pub selected: Option<String>,
    /// The way down to an element that is to be shown as soon as it is there, and whether to select it.
    reveal: Option<(Vec<String>, bool)>,
    visible: bool,
    pub scroll: UniformListScrollHandle,
}

impl Tree {
    fn set_header(&mut self, params: &Value) {
        self.title = text(params, "title");
        self.description = text(params, "description");
        self.message = text(params, "message");
        self.badge = params.get("badge").and_then(|b| Some((b.get("value")?.as_u64()?, text(b, "tooltip"))));
        self.collapse_all = params.get("showCollapseAll").and_then(Value::as_bool).unwrap_or(false);
    }

    pub fn node(&self, handle: &str) -> Option<&Node> {
        self.nodes.get(handle)
    }

    pub fn is_open(&self, node: &Node) -> bool {
        node.has_children() && self.open.get(&node.handle).copied().unwrap_or(node.collapsible == 2)
    }

    /// Nothing is known yet.
    pub fn is_new(&self) -> bool {
        self.error.is_none() && !self.children.contains_key(ROOT)
    }

    /// The lines on screen: an element and how deep it is.
    pub fn rows(&self) -> Vec<(&Node, usize)> {
        let mut rows = Vec::new();
        // An `id` given twice could otherwise put an element inside itself.
        let mut seen = HashSet::new();
        self.add_rows(ROOT, 0, &mut seen, &mut rows);
        rows
    }

    fn add_rows<'a>(&'a self, parent: &str, depth: usize, seen: &mut HashSet<&'a str>, rows: &mut Vec<(&'a Node, usize)>) {
        for node in self.children.get(parent).into_iter().flatten().filter_map(|h| self.nodes.get(h)) {
            if !seen.insert(&node.handle) {
                continue;
            }
            rows.push((node, depth));
            if self.is_open(node) {
                self.add_rows(&node.handle, depth + 1, seen, rows);
            }
        }
    }

    /// The elements on screen whose children have to be asked for. Those below one that is out of date wait for it.
    fn missing(&self) -> Vec<String> {
        if !self.fresh.contains(ROOT) {
            return if self.loading.contains_key(ROOT) { Vec::new() } else { vec![ROOT.to_owned()] };
        }
        let mut stale_at: Option<usize> = None;
        let mut missing = Vec::new();
        for (node, depth) in self.rows() {
            if stale_at.is_some_and(|d| depth > d) {
                continue;
            }
            stale_at = None;
            if self.is_open(node) && !self.fresh.contains(&node.handle) {
                stale_at = Some(depth);
                if !self.loading.contains_key(&node.handle) {
                    missing.push(node.handle.clone());
                }
            }
        }
        missing
    }

    /// The children of `parent` came, asked for at `epoch`.
    fn set_children(&mut self, parent: &str, epoch: u64, answer: Result<Value, String>) {
        self.loading.remove(parent);
        match answer {
            Ok(items) => {
                let nodes: Vec<Node> = items.as_array().into_iter().flatten().filter_map(Node::from_wire).collect();
                let handles: Vec<String> = nodes.iter().map(|n| n.handle.clone()).collect();
                self.nodes.extend(nodes.into_iter().map(|n| (n.handle.clone(), n)));
                let before = self.children.insert(parent.to_owned(), handles.clone()).unwrap_or_default();
                for gone in before.iter().filter(|h| !handles.contains(h)) {
                    self.forget(gone);
                }
                if parent == ROOT {
                    self.error = None;
                }
            }
            Err(error) if parent == ROOT => self.error = Some(error),
            Err(error) => eprintln!("[ext] the children of {parent} could not be read: {error}"),
        }
        // One that failed is not asked for again until something changes.
        if epoch == self.epoch {
            self.fresh.insert(parent.to_owned());
        }
    }

    fn forget(&mut self, handle: &str) {
        self.nodes.remove(handle);
        self.fresh.remove(handle);
        for child in self.children.remove(handle).unwrap_or_default() {
            self.forget(&child);
        }
    }

    /// The extension changed some elements, or everything.
    fn changed(&mut self, params: &Value) {
        self.epoch += 1;
        let Some(items) = params.get("items").and_then(Value::as_array) else {
            self.fresh.clear();
            return;
        };
        for node in items.iter().filter_map(Node::from_wire) {
            self.make_stale(&node.handle);
            self.nodes.insert(node.handle.clone(), node);
        }
    }

    fn make_stale(&mut self, handle: &str) {
        if self.fresh.remove(handle) {
            for child in self.children.get(handle).cloned().unwrap_or_default() {
                self.make_stale(&child);
            }
        }
    }

    fn row_of(&self, handle: &str) -> Option<usize> {
        self.rows().iter().position(|(n, _)| n.handle == handle)
    }

    /// Go on to the element to be shown, as far as the tree is there.
    fn settle_reveal(&mut self) {
        let Some((path, select)) = self.reveal.take() else { return };
        let Some((last, above)) = path.split_last() else { return };
        for handle in above {
            self.open.insert(handle.clone(), true);
        }
        match self.row_of(last) {
            Some(row) => {
                if select {
                    self.selected = Some(last.clone());
                }
                self.scroll.scroll_to_item(row, ScrollStrategy::Center);
            }
            // Its parents are still to come. If everything is there, it is gone.
            None if !self.missing().is_empty() || !self.loading.is_empty() => self.reveal = Some((path, select)),
            None => {}
        }
    }

    pub fn close_all(&mut self) {
        let open: Vec<String> = self.nodes.values().filter(|n| n.has_children()).map(|n| n.handle.clone()).collect();
        self.open = open.into_iter().map(|h| (h, false)).collect();
        self.selected = None;
    }
}

impl Workspace {
    /// Read the views of the installed extensions again.
    pub(crate) fn refresh_ext_views(&mut self) {
        self.ext_views.contributed = Contributed::gather(&self.extensions);
        self.ext_views.asked.clear();
        self.refresh_ext_config();
        if self.sidebar_view == SidebarView::Views && !self.ext_views.contributed.containers.iter().any(|c| c.id == self.ext_views.container) {
            self.sidebar_view = SidebarView::Explorer;
            if self.focus == Focus::Views {
                self.focus = Focus::Explorer;
            }
        }
    }

    pub(crate) fn refresh_ext_config(&mut self) {
        let mut config = serde_json::Map::new();
        for extension in &self.extensions {
            config.extend(extension.configuration_defaults());
        }
        if let Value::Object(settings) = self.host_settings() {
            config.extend(settings);
        }
        self.ext_views.config = config;
    }

    /// The value of a context key, with those of one element or view first.
    fn context_value(&self, key: &str, about: &[(&str, &str)]) -> Value {
        if let Some((_, value)) = about.iter().find(|(k, _)| *k == key) {
            return json!(value);
        }
        if let Some(value) = self.host_state.contexts.get(key) {
            return value.clone();
        }
        match key {
            "isWindows" => json!(cfg!(windows)),
            "isLinux" => json!(cfg!(target_os = "linux")),
            "isMac" => json!(cfg!(target_os = "macos")),
            "workspaceFolderCount" => json!(1),
            "workbenchState" => json!("folder"),
            "isWorkspaceTrusted" => json!(true),
            "editorLangId" | "resourceLangId" => self.active_doc().map_or(Value::Null, |d| json!(crate::host_support::language_id_of(d))),
            "resourceScheme" => self.active_doc().map_or(Value::Null, |_| json!("file")),
            "editorIsOpen" => json!(self.active_doc().is_some()),
            "focusedView" if self.focus == Focus::Views => json!(self.ext_views.focused),
            _ => key.strip_prefix("config.").and_then(|name| self.ext_views.config.get(name)).cloned().unwrap_or(Value::Null),
        }
    }

    pub(crate) fn when_holds(&self, clause: &str, about: &[(&str, &str)]) -> bool {
        when::holds(clause, &|key| self.context_value(key, about))
    }

    /// The views of a container that are there now.
    pub(crate) fn views_in<'a>(&'a self, container: &'a str) -> impl Iterator<Item = &'a View> + 'a {
        self.ext_views.contributed.views.iter().filter(move |v| v.container == container && self.when_holds(&v.when, &[]))
    }

    /// Containers with an icon of their own.
    pub(crate) fn own_containers(&self) -> Vec<&forge_ext_host::views::Container> {
        self.ext_views.contributed.containers.iter().filter(|c| self.when_holds(&c.when, &[]) && self.views_in(&c.id).next().is_some()).collect()
    }

    pub(crate) fn view_open(&self, view: &View) -> bool {
        let shared = SHARED.iter().any(|(id, _)| *id == view.container);
        // The only one in its container has no header to open it with. Below the files, a view takes room from them.
        (!shared && self.views_in(&view.container).count() == 1) || self.ext_views.open.get(&view.id).copied().unwrap_or(!shared && !view.closed)
    }

    pub(crate) fn tree(&self, view: &str) -> Option<&Tree> {
        self.host_state.trees.get(view)
    }

    /// The views whose trees can be seen.
    fn views_on_screen(&self) -> Vec<String> {
        if !self.sidebar_visible {
            return Vec::new();
        }
        let container = match SHARED.iter().find(|(_, view)| *view == self.sidebar_view) {
            Some((id, _)) => id,
            None if self.sidebar_view == SidebarView::Views => self.ext_views.container.as_str(),
            None => return Vec::new(),
        };
        self.views_in(container).filter(|v| self.view_open(v)).map(|v| v.id.clone()).collect()
    }

    /// Start the extensions of the views on screen and ask for what their trees lack. Called on each tick.
    pub(crate) fn settle_trees(&mut self) {
        if self.ext_views.contributed.views.is_empty() {
            return;
        }
        let shown = self.views_on_screen();
        for id in &shown {
            if self.ext_views.asked.insert(id.clone()) {
                self.activate_for(ActivationEvent::View(id.clone()));
            }
        }
        let mut told = Vec::new();
        let mut wanted = Vec::new();
        for (id, tree) in &mut self.host_state.trees {
            let visible = shown.contains(id);
            if std::mem::replace(&mut tree.visible, visible) != visible {
                told.push(json!({ "view": id, "visible": visible }));
            }
            if visible {
                tree.settle_reveal();
                for item in tree.missing() {
                    tree.loading.insert(item.clone(), tree.epoch);
                    wanted.push((id.clone(), item, tree.epoch));
                }
            }
        }
        let Some(host) = self.host.as_mut() else { return };
        for params in told {
            host.notify("tree.visible", params);
        }
        for (view, item, epoch) in wanted {
            let rx = host.request("tree.children", json!({ "view": view, "item": item }));
            self.host_state.expect(rx, Pending::Children { view, item, epoch });
        }
    }

    pub(crate) fn tree_children(&mut self, view: &str, item: &str, epoch: u64, answer: Result<Value, String>) {
        if let Some(tree) = self.host_state.trees.get_mut(view) {
            tree.set_children(item, epoch, answer);
            tree.settle_reveal();
        }
    }

    pub(crate) fn on_tree_notification(&mut self, method: &str, params: &Value) {
        let Some(view) = text(params, "view") else { return };
        match method {
            "tree.registered" => {
                let mut tree = Tree::default();
                tree.set_header(params);
                self.host_state.trees.insert(view, tree);
            }
            "tree.disposed" => {
                self.host_state.trees.remove(&view);
            }
            "tree.updated" => {
                if let Some(tree) = self.host_state.trees.get_mut(&view) {
                    tree.set_header(params);
                }
            }
            "tree.changed" => {
                if let Some(tree) = self.host_state.trees.get_mut(&view) {
                    tree.changed(params);
                }
            }
            "tree.reveal" => {
                let on = |key: &str| params.get(key).and_then(Value::as_bool).unwrap_or(false);
                let path: Vec<String> = params.get("path").and_then(Value::as_array).into_iter().flatten().filter_map(|h| h.as_str().map(str::to_owned)).collect();
                let Some(tree) = self.host_state.trees.get_mut(&view) else { return };
                if let Some(last) = path.last().filter(|_| on("expand")) {
                    tree.open.insert(last.clone(), true);
                }
                tree.reveal = Some((path, on("select")));
                self.show_view(&view, on("focus"));
            }
            _ => {}
        }
    }

    /// Bring a view on screen, opened.
    pub(crate) fn show_view(&mut self, id: &str, focus: bool) {
        let Some(container) = self.ext_views.contributed.view(id).map(|v| v.container.clone()) else { return };
        self.ext_views.open.insert(id.to_owned(), true);
        self.show_container(&container, focus);
        if focus {
            self.ext_views.focused = id.to_owned();
            self.focus = Focus::Views;
        }
    }

    /// Open or close a view with its header. The keyboard goes into one that opens and leaves one that closes.
    pub(crate) fn open_view(&mut self, id: &str, open: bool) {
        self.ext_views.open.insert(id.to_owned(), open);
        self.save_ui_state();
        if open {
            self.ext_views.focused = id.to_owned();
            self.focus = Focus::Views;
        } else if self.focus == Focus::Views && self.ext_views.focused == id {
            self.focus_views();
        }
    }

    pub(crate) fn show_container(&mut self, id: &str, focus: bool) {
        self.sidebar_visible = true;
        match SHARED.iter().find(|(shared, _)| *shared == id) {
            Some((_, view)) => self.sidebar_view = *view,
            None => {
                self.sidebar_view = SidebarView::Views;
                self.ext_views.container = id.to_owned();
            }
        }
        if focus && self.sidebar_view == SidebarView::Views {
            self.focus_views();
        }
    }

    /// The keyboard goes to the first open view of the container on screen, unless it is in one of them.
    pub(crate) fn focus_views(&mut self) {
        let shown = self.views_on_screen();
        if !shown.contains(&self.ext_views.focused) {
            self.ext_views.focused = shown.into_iter().next().unwrap_or_default();
        }
        self.focus = match self.sidebar_view {
            // The last one below the files or the changes was closed.
            SidebarView::Explorer if self.ext_views.focused.is_empty() => Focus::Explorer,
            SidebarView::Git if self.ext_views.focused.is_empty() => Focus::Scm,
            _ => Focus::Views,
        };
    }

    /// Commands every view and container has. True if `id` is one of them; it is done unless `only_ask`.
    pub(crate) fn view_command(&mut self, id: &str, only_ask: bool) -> bool {
        let all = &self.ext_views.contributed;
        if let Some(container) = id.strip_prefix("workbench.view.extension.").filter(|c| all.containers.iter().any(|known| known.id == *c)) {
            if !only_ask {
                self.show_container(container, true);
            }
            return true;
        }
        if let Some(view) = id.strip_suffix(".focus").or_else(|| id.strip_suffix(".open")).filter(|v| all.view(v).is_some()) {
            if !only_ask {
                self.show_view(view, true);
            }
            return true;
        }
        let tree = id.strip_prefix("workbench.actions.treeView.").and_then(|rest| rest.rsplit_once('.'));
        let Some((view, op)) = tree.filter(|(view, op)| all.view(view).is_some() && matches!(*op, "collapseAll" | "refresh")) else { return false };
        if let Some(tree) = self.host_state.trees.get_mut(view).filter(|_| !only_ask) {
            match op {
                "refresh" => tree.changed(&Value::Null),
                _ => tree.close_all(),
            }
        }
        true
    }

    /// Palette entries that bring a container or a view on screen.
    pub(crate) fn view_items(&self, query: &str) -> Vec<Item> {
        let containers = self.own_containers().into_iter().map(|c| (c.title.clone(), format!("workbench.view.extension.{}", c.id)));
        let shared = SHARED.iter().flat_map(|(id, _)| self.views_in(id)).map(|v| (v.name.clone(), format!("{}.focus", v.id)));
        containers
            .chain(shared)
            .map(|(title, command)| Item { label: format!("View: Show {title}"), detail: String::new(), positions: Vec::new(), action: ItemAction::ExtCommand(command) })
            .filter(|i| i.label.to_lowercase().contains(query))
            .collect()
    }

    fn tell_tree(&self, method: &str, params: Value) {
        if let Some(host) = self.host.as_ref() {
            host.notify(method, params);
        }
    }

    pub(crate) fn select_node(&mut self, view: &str, handle: &str) {
        self.focus = Focus::Views;
        self.ext_views.focused = view.to_owned();
        let Some(tree) = self.host_state.trees.get_mut(view) else { return };
        if tree.selected.as_deref() != Some(handle) {
            tree.selected = Some(handle.to_owned());
            self.tell_tree("tree.selected", json!({ "view": view, "item": handle }));
        }
    }

    pub(crate) fn toggle_node(&mut self, view: &str, handle: &str) {
        let Some(tree) = self.host_state.trees.get_mut(view) else { return };
        let Some(open) = tree.nodes.get(handle).filter(|n| n.has_children()).map(|n| !tree.is_open(n)) else { return };
        tree.open.insert(handle.to_owned(), open);
        self.tell_tree("tree.expanded", json!({ "view": view, "item": handle, "expanded": open }));
        self.settle_trees();
    }

    pub(crate) fn tick_node(&mut self, view: &str, handle: &str) {
        let Some(node) = self.host_state.trees.get_mut(view).and_then(|t| t.nodes.get_mut(handle)) else { return };
        let Some(on) = node.checkbox.map(|on| !on) else { return };
        node.checkbox = Some(on);
        self.tell_tree("tree.checked", json!({ "view": view, "item": handle, "checked": on }));
    }

    /// A click on an element, or Enter: its command, or else open or close it.
    pub(crate) fn use_node(&mut self, view: &str, handle: &str) {
        match self.tree(view).and_then(|t| t.node(handle)).map(|n| n.runs) {
            Some(true) => {
                if let Some(host) = self.host.as_mut() {
                    let rx = host.request("tree.run", json!({ "view": view, "item": handle }));
                    self.host_state.expect(rx, Pending::Command(format!("The command of this item in {view}")));
                }
            }
            Some(false) => self.toggle_node(view, handle),
            None => {}
        }
    }

    /// Run a command of a menu or a button, for an element if it belongs to one.
    pub(crate) fn run_view_command(&mut self, command: &str, item: Option<(String, String)>, cx: &mut Context<Self>) {
        match (item, self.host.as_mut()) {
            (Some((view, item)), Some(host)) => {
                let rx = host.request("tree.action", json!({ "view": view, "item": item, "command": command }));
                self.host_state.expect(rx, Pending::Command(command.to_owned()));
            }
            _ => self.run_ext_command(command, cx),
        }
    }

    /// The commands of a menu of a view, or of its elements with the context `item`.
    pub(crate) fn view_menu(&self, menu: &str, view: &str, item: Option<&str>) -> Vec<MenuCommand> {
        let mut about = vec![("view", view)];
        if let Some(context) = item {
            about.push(("viewItem", context));
        }
        let all = &self.ext_views.contributed;
        all.menu(menu, &|clause| self.when_holds(clause, &about))
            .into_iter()
            .map(|(group, command)| {
                let info = all.commands.get(&command);
                let title = info.map(|i| strip_codicons(&i.title)).filter(|t| !t.is_empty()).unwrap_or_else(|| command.clone());
                let enabled = info.is_none_or(|i| self.when_holds(&i.enabled, &about));
                MenuCommand { group, command, title, enabled }
            })
            .collect()
    }

    /// The right-click menu of an element, or the "..." of a view.
    pub(crate) fn open_view_menu(&mut self, view: &str, item: Option<&str>, position: Point<Pixels>, cx: &mut Context<Self>) {
        let node = item.and_then(|h| self.tree(view)?.node(h));
        let (menu, buttons) = if node.is_some() { ("view/item/context", "inline") } else { ("view/title", "navigation") };
        let mut entries = Vec::new();
        let mut last: Option<String> = None;
        for MenuCommand { group, command, title, enabled } in self.view_menu(menu, view, node.map(|n| n.context.as_str())).into_iter().filter(|c| c.group != buttons) {
            if last.as_ref().is_some_and(|l| *l != group) {
                entries.push(MenuEntry::Separator);
            }
            last = Some(group);
            let item = node.map(|n| (view.to_owned(), n.handle.clone()));
            entries.push(self.menu_item(&title, MenuAction::Ext { command, item }, None, enabled));
        }
        if !entries.is_empty() {
            self.context_menu = Some(ContextMenu { position, entries, target: None, bar: None, selected: None });
        }
        cx.notify();
    }

    /// Keys in a tree, the same as in the Explorer. Space ticks a box.
    pub(crate) fn view_key(&mut self, k: &Keystroke) -> bool {
        let m = k.modifiers;
        if m.control || m.alt || m.platform || m.shift {
            return false;
        }
        if k.key == "escape" {
            self.focus = Focus::Editor;
            return true;
        }
        let view = self.ext_views.focused.clone();
        let Some(tree) = self.host_state.trees.get(&view) else { return false };
        let rows: Vec<(String, usize)> = tree.rows().into_iter().map(|(n, depth)| (n.handle.clone(), depth)).collect();
        let Some(last) = rows.len().checked_sub(1) else { return false };
        let at = tree.selected.as_ref().and_then(|s| rows.iter().position(|(h, _)| h == s));
        let open = at.and_then(|i| tree.node(&rows[i].0)).map(|n| (n.has_children(), tree.is_open(n), n.checkbox.is_some()));
        let to = match (k.key.as_str(), at) {
            ("down" | "up" | "home", None) => 0,
            ("down", Some(i)) => (i + 1).min(last),
            ("up", Some(i)) => i.saturating_sub(1),
            ("home", _) => 0,
            ("end", _) => last,
            ("right", Some(i)) => match open {
                Some((true, false, _)) => {
                    self.toggle_node(&view, &rows[i].0);
                    i
                }
                // Into it.
                Some((true, true, _)) if rows.get(i + 1).is_some_and(|r| r.1 > rows[i].1) => i + 1,
                _ => i,
            },
            ("left", Some(i)) => match open {
                Some((true, true, _)) => {
                    self.toggle_node(&view, &rows[i].0);
                    i
                }
                // To what it is in.
                _ => rows[..i].iter().rposition(|r| r.1 < rows[i].1).unwrap_or(i),
            },
            ("space", Some(i)) if open.is_some_and(|o| o.2) => {
                self.tick_node(&view, &rows[i].0);
                i
            }
            ("enter" | "space", Some(i)) => {
                self.use_node(&view, &rows[i].0);
                return true;
            }
            _ => return false,
        };
        self.select_node(&view, &rows[to].0);
        if let Some(tree) = self.host_state.trees.get(&view) {
            tree.scroll.scroll_to_item(to, ScrollStrategy::Center);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(handle: &str, collapsible: u64) -> Value {
        json!({ "handle": handle, "label": handle, "collapsible": collapsible })
    }

    fn give(tree: &mut Tree, parent: &str, items: Value) {
        let epoch = tree.epoch;
        tree.set_children(parent, epoch, Ok(items));
    }

    fn shown(tree: &Tree) -> Vec<String> {
        tree.rows().iter().map(|(n, depth)| format!("{}{}", " ".repeat(*depth), n.label)).collect()
    }

    /// `a` begins open with `a1`; `b` begins closed.
    fn sample() -> Tree {
        let mut tree = Tree::default();
        assert_eq!(tree.missing(), [""]);
        give(&mut tree, "", json!([item("a", 2), item("b", 1)]));
        assert_eq!(tree.missing(), ["a"], "what is closed is not asked for");
        give(&mut tree, "a", json!([item("a1", 2)]));
        assert_eq!(tree.missing(), ["a1"]);
        give(&mut tree, "a1", json!([]));
        assert!(tree.missing().is_empty());
        tree
    }

    #[test]
    fn a_tree_is_asked_for_as_it_comes_on_screen() {
        let mut tree = sample();
        assert_eq!(shown(&tree), ["a", " a1", "b"]);
        tree.open.insert("b".into(), true);
        assert_eq!(tree.missing(), ["b"]);
        tree.loading.insert("b".into(), tree.epoch);
        assert!(tree.missing().is_empty(), "asked for once");
        tree.close_all();
        assert_eq!(shown(&tree), ["a", "b"]);
    }

    #[test]
    fn a_change_keeps_what_is_shown_until_the_new_is_there() {
        let mut tree = sample();
        tree.changed(&json!({ "all": true }));
        assert_eq!(shown(&tree), ["a", " a1", "b"]);
        assert_eq!(tree.missing(), [""], "from the top down");
        give(&mut tree, "", json!([item("a", 1), item("c", 0)]));
        assert_eq!(shown(&tree), ["a", "c"], "`a` was never opened by hand, and begins closed now");
        assert!(tree.node("b").is_none());
        tree.open.insert("a".into(), true);
        assert_eq!(tree.missing(), ["a"]);

        // An answer from before a change is shown, and asked for again.
        let old = tree.epoch;
        tree.loading.insert("a".into(), old);
        tree.changed(&json!({ "items": [{ "handle": "a", "label": "A", "collapsible": 1 }] }));
        tree.set_children("a", old, Ok(json!([item("a2", 0)])));
        assert_eq!(shown(&tree), ["A", " a2", "c"]);
        assert_eq!(tree.missing(), ["a"]);
    }

    #[test]
    fn a_failure_is_told_and_not_repeated() {
        let mut tree = Tree::default();
        tree.set_children("", 0, Err("no network".into()));
        assert_eq!(tree.error.as_deref(), Some("no network"));
        assert!(tree.missing().is_empty() && !tree.is_new());
        tree.changed(&Value::Null);
        assert_eq!(tree.missing(), [""]);
        give(&mut tree, "", json!([item("a", 0)]));
        assert!(tree.error.is_none());
    }

    #[test]
    fn what_is_revealed_opens_its_parents_first() {
        let mut tree = sample();
        tree.reveal = Some((vec!["b".into(), "b1".into(), "b2".into()], true));
        tree.settle_reveal();
        assert_eq!((tree.missing(), tree.selected.clone()), (vec!["b".to_owned()], None));
        give(&mut tree, "b", json!([item("b1", 1)]));
        tree.settle_reveal();
        give(&mut tree, "b1", json!([item("b2", 0)]));
        tree.settle_reveal();
        assert_eq!(tree.selected.as_deref(), Some("b2"));
        assert!(tree.reveal.is_none());
        tree.reveal = Some((vec!["gone".into()], true));
        tree.settle_reveal();
        assert!(tree.reveal.is_none(), "not looked for for ever");
    }

    #[test]
    fn an_element_inside_itself_does_not_go_on_for_ever() {
        let mut tree = Tree::default();
        give(&mut tree, "", json!([item("a", 2)]));
        give(&mut tree, "a", json!([item("a", 2), item("b", 0)]));
        assert_eq!(shown(&tree), ["a", " b"]);
        tree.changed(&json!({ "items": [item("a", 2)] }));
        give(&mut tree, "", json!([]));
        assert!(shown(&tree).is_empty());
    }

    #[test]
    fn elements_are_read_and_bad_ones_dropped() {
        let node = Node::from_wire(&json!({ "handle": "h", "label": "$(star) A\nb", "icon": { "codicon": "book", "color": "charts.red" }, "checkbox": false, "runs": true })).unwrap();
        assert_eq!((node.label.as_str(), node.checkbox, node.runs), ("A b", Some(false), true));
        assert_eq!(node.icon, Some(NodeIcon::Codicon("book".into(), Some("charts.red".into()))));
        assert!(Node::from_wire(&json!({ "label": "no handle" })).is_none());
        let bare = Node::from_wire(&json!({ "handle": "h", "label": "", "icon": { "light": "l.svg" } })).unwrap();
        assert_eq!((bare.icon, bare.collapsible, bare.checkbox), (None, 0, None));
    }
}
