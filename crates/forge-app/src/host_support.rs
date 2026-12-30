//! The extension host in the app: starting Node, activating extensions on their events,
//! keeping the host's view of open documents current, and acting on what extensions ask for
//! (status bar items, diagnostics, messages, edits, commands).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use forge_core::commands::Command;
use forge_core::settings::config_dir;
use forge_ext_host::host::{find_node, install_host_files, ActivationEvent, ExtHost, Incoming};
use forge_ext_host::Extension;
use forge_lsp::{Diagnostic, Position, Range, Severity, TextEditSpec};
use forge_syntax::Language;
use gpui::Context;
use serde_json::{json, Value};

use crate::lsp::RequestTag;
use crate::workspace::{Doc, Item, ItemAction, Workspace};

/// Changes are sent to the host at most this often per tick.
const SYNC_INTERVAL: Duration = Duration::from_millis(100);
/// Output kept per channel.
const MAX_OUTPUT_BYTES: usize = 1 << 20;
/// How many files are looked through for one that starts an extension.
const FILES_LOOKED_AT: usize = 50_000;

#[derive(Clone, Debug, PartialEq)]
pub struct ExtStatus {
    pub text: String,
    pub tooltip: Option<String>,
    pub command: Option<String>,
    /// 1 = left, 2 = right.
    pub alignment: u8,
    pub priority: i64,
    pub visible: bool,
}

/// What a request to the host was for, so its answer can be routed.
pub(crate) enum Pending {
    Init,
    Activate(String),
    Command(String),
    /// The children of an element of a tree.
    Children { view: String, item: String, epoch: u64 },
    /// A `provide.<kind>` request: the LSP-shaped answer is handled as `tag`; when no provider took the file, `fallback` runs.
    Provide { tag: RequestTag, fallback: Fallback },
}

/// What to do when no extension provider handled a request: ask the language server instead.
pub(crate) enum Fallback {
    At(String, RequestTag),
    Completion,
    Hover(u64, usize, usize),
    Format(bool),
    /// Range formatting through the language server (the selection is read again).
    FormatRange,
    /// Code actions: nothing from the extensions; count the answer as empty so the language server's can finish the list.
    NoCodeActions,
}

struct SentDoc {
    revision: u64,
    dirty: bool,
    path: String,
}

#[derive(Default)]
pub struct HostState {
    /// Node was not found or the host could not start: not retried until a restart is asked for.
    pub failed: bool,
    pub ready: bool,
    pub active: HashSet<String>,
    pub activating: HashSet<String>,
    /// Commands queued until their extension finishes activating.
    after_activation: HashMap<String, Vec<String>>,
    /// Commands extension code has registered.
    pub commands: HashSet<String>,
    /// The kinds of language feature extensions have providers for (`completion`, `hover`, `definition`, `formatting`).
    pub providers: HashSet<String>,
    pub status: BTreeMap<String, ExtStatus>,
    /// The trees extensions have made, by the id of their view.
    pub(crate) trees: HashMap<String, crate::ext_tree::Tree>,
    /// What extensions have set for `when` clauses.
    pub contexts: HashMap<String, Value>,
    /// Which files that start an extension there are, once they were looked for.
    looking_for: Option<Receiver<Vec<String>>>,
    pub output: BTreeMap<String, String>,
    /// Diagnostics per collection and file, as extensions last published them.
    diagnostics: HashMap<String, HashMap<String, (PathBuf, Vec<Diagnostic>)>>,
    pending: Vec<(Receiver<Result<Value, String>>, Pending)>,
    docs: HashMap<String, SentDoc>,
    editor: Option<(String, Vec<[usize; 4]>)>,
    last_sync: Option<Instant>,
}

impl HostState {
    pub(crate) fn expect(&mut self, answer: Receiver<Result<Value, String>>, kind: Pending) {
        self.pending.push((answer, kind));
    }

    /// No extension is starting.
    pub(crate) fn idle(&self) -> bool {
        self.activating.is_empty()
    }
}

/// Those of `patterns` that match a file in one of `roots`.
fn patterns_found(roots: &[PathBuf], patterns: HashSet<String>) -> Vec<String> {
    // Only read when a pattern needs it.
    let files: std::cell::OnceCell<Vec<String>> = std::cell::OnceCell::new();
    let list = || {
        let in_root = |root: &PathBuf| {
            let files = forge_core::project_search::list_files(std::slice::from_ref(root), FILES_LOOKED_AT);
            files.into_iter().filter_map(|f| Some(f.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/"))).collect::<Vec<_>>()
        };
        roots.iter().flat_map(in_root).collect()
    };
    let is_there = |pattern: &String| {
        if !pattern.contains(['*', '?', '{', '[']) {
            return roots.iter().any(|r| r.join(pattern).exists());
        }
        forge_ext_host::host::path_glob(pattern).is_some_and(|glob| files.get_or_init(list).iter().any(|f| glob.is_match(f)))
    };
    patterns.into_iter().filter(is_there).collect()
}

fn key_of(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

/// `$(icon-name)` codicon references have no glyphs here: drop them.
pub fn strip_codicons(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("$(") {
        match rest[start..].find(')') {
            Some(end) if rest[start + 2..start + end].chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '~') => {
                out.push_str(&rest[..start]);
                rest = &rest[start + end + 1..];
            }
            _ => {
                out.push_str(&rest[..start + 2]);
                rest = &rest[start + 2..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of a short Markdown text, line by line, without the marks for bold, code, headings and links.
pub fn strip_marks(text: &str) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('#').trim_start().replace("**", "").replace('`', "");
        let mut out = String::new();
        let mut rest = line.as_str();
        // `[words](address)` keeps its words.
        while let Some(start) = rest.find('[') {
            let link = rest[start..].find("](").and_then(|mid| Some((start + mid, start + mid + rest[start + mid..].find(')')?)));
            let Some((mid, end)) = link else { break };
            out.push_str(&rest[..start]);
            out.push_str(&rest[start + 1..mid]);
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        lines.push(strip_codicons(&out));
    }
    lines.retain(|l| !l.is_empty() && !l.chars().all(|c| c == '-'));
    lines.join("\n")
}

pub fn diagnostic_from_wire(value: &Value) -> Option<Diagnostic> {
    let range = value.get("range")?.as_array()?;
    let n = |i: usize| range.get(i).and_then(Value::as_u64).map(|v| v as usize);
    let severity = match value.get("severity").and_then(Value::as_u64) {
        Some(0) | None => Severity::Error,
        Some(1) => Severity::Warning,
        Some(2) => Severity::Information,
        Some(_) => Severity::Hint,
    };
    Some(Diagnostic {
        range: Range { start: Position { line: n(0)?, character: n(1)? }, end: Position { line: n(2)?, character: n(3)? } },
        severity,
        message: value.get("message")?.as_str()?.to_owned(),
        source: value.get("source").and_then(Value::as_str).map(str::to_owned),
    })
}

pub fn edits_from_wire(changes: &Value) -> Vec<(PathBuf, Vec<TextEditSpec>)> {
    let Some(files) = changes.as_array() else { return Vec::new() };
    files
        .iter()
        .filter_map(|file| {
            let path = PathBuf::from(file.get("path")?.as_str()?);
            let edits = file
                .get("edits")?
                .as_array()?
                .iter()
                .filter_map(|e| {
                    let r = e.get("range")?.as_array()?;
                    let n = |i: usize| r.get(i).and_then(Value::as_u64).map(|v| v as usize);
                    Some(TextEditSpec { range: Range { start: Position { line: n(0)?, character: n(1)? }, end: Position { line: n(2)?, character: n(3)? } }, new_text: e.get("newText")?.as_str()?.to_owned() })
                })
                .collect();
            Some((path, edits))
        })
        .collect()
}

pub(crate) fn language_id_of(doc: &Doc) -> String {
    doc.language.map(|l| l.language_id().to_owned()).or_else(|| doc.ext_lang.as_ref().map(|l| l.id.clone())).unwrap_or_else(|| "plaintext".to_owned())
}

impl Workspace {
    fn host_extensions(&self) -> Vec<&Extension> {
        self.extensions.iter().filter(|e| e.needs_node_host()).collect()
    }

    /// The user's settings.json as an object, for `workspace.getConfiguration`.
    pub(crate) fn host_settings(&self) -> Value {
        std::fs::read_to_string(config_dir().join("settings.json"))
            .ok()
            .and_then(|text| forge_core::jsonc::parse(&text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    }

    /// Start the host if some installed extension needs it. False if it is not running.
    pub fn ensure_host(&mut self) -> bool {
        if self.host.is_some() {
            return true;
        }
        if self.host_state.failed || self.host_extensions().is_empty() {
            return false;
        }
        let Some(node) = find_node() else {
            self.host_state.failed = true;
            self.warn("Extensions with code need Node.js on PATH; it was not found");
            return false;
        };
        let dir = config_dir().join("extension-host");
        let started = install_host_files(&dir.join("runtime")).and_then(|script| ExtHost::start(&node, &script, self.root()));
        let mut host = match started {
            Ok(host) => host,
            Err(error) => {
                self.host_state.failed = true;
                self.fail(format!("Could not start the extension host: {error:#}"));
                return false;
            }
        };
        let mut languages: Vec<String> = Language::ALL.iter().map(|l| l.language_id().to_owned()).collect();
        languages.extend(self.ext_langs.iter().map(|l| l.id.clone()));
        languages.push("plaintext".to_owned());
        let init = host.request(
            "init",
            json!({
                "extensions": self.host_extensions().iter().map(|e| e.host_description()).collect::<Vec<_>>(),
                "settings": self.host_settings(),
                "folders": [self.root().to_string_lossy()],
                "languages": languages,
                "storageDir": dir.join("storage").to_string_lossy(),
            }),
        );
        self.host_state.pending.push((init, Pending::Init));
        self.host = Some(host);
        true
    }

    /// A document was opened: start the extensions that activate for its language.
    pub fn activate_for_doc(&mut self, doc_ix: usize) {
        let id = language_id_of(&self.docs[doc_ix]);
        self.activate_for(ActivationEvent::Language(id));
    }

    /// Start every extension that declares `event`.
    pub fn activate_for(&mut self, event: ActivationEvent) {
        let ids: Vec<String> = self.host_extensions().iter().filter(|e| e.activates_on(&event)).map(|e| e.id()).collect();
        for id in ids {
            self.activate_extension(&id, None);
        }
    }

    /// Start the extensions that start with the window, and look for the files that others wait for.
    pub(crate) fn activate_at_startup(&mut self) {
        self.activate_for(ActivationEvent::Startup);
        let patterns: HashSet<String> = self.host_extensions().iter().flat_map(|e| e.workspace_patterns()).map(str::to_owned).collect();
        if patterns.is_empty() {
            return;
        }
        let roots = self.tree.roots();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(patterns_found(&roots, patterns));
        });
        self.host_state.looking_for = Some(rx);
    }

    /// Start the extensions whose files were found. Called on each tick.
    pub(crate) fn poll_workspace_files(&mut self) {
        let Some(found) = self.host_state.looking_for.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.host_state.looking_for = None;
        for pattern in found {
            self.activate_for(ActivationEvent::WorkspaceContains(pattern));
        }
    }

    /// Activate `id`; `then` is a command to run once it is up.
    fn activate_extension(&mut self, id: &str, then: Option<String>) {
        if self.host_state.active.contains(id) {
            if let Some(command) = then {
                self.send_command(&command, Vec::new());
            }
            return;
        }
        if let Some(command) = then {
            self.host_state.after_activation.entry(id.to_owned()).or_default().push(command);
        }
        if self.host_state.activating.contains(id) || !self.ensure_host() {
            return;
        }
        self.host_state.activating.insert(id.to_owned());
        if let Some(host) = self.host.as_mut() {
            let rx = host.request("activate", json!({ "id": id }));
            self.host_state.pending.push((rx, Pending::Activate(id.to_owned())));
        }
    }

    fn send_command(&mut self, id: &str, args: Vec<Value>) {
        if let Some(host) = self.host.as_mut() {
            let rx = host.request("executeCommand", json!({ "command": id, "args": args }));
            self.host_state.pending.push((rx, Pending::Command(id.to_owned())));
        }
    }

    /// Run a command: an extension's (starting it if needed) or one of Bracer's own.
    pub fn run_ext_command(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.host_state.commands.contains(id) {
            self.send_command(id, Vec::new());
            return;
        }
        let owner = self.host_extensions().iter().find(|e| e.contributes_command(id)).map(|e| e.id());
        match (owner, Command::from_id(id)) {
            (Some(owner), _) => {
                self.activate_extension(&owner, Some(id.to_owned()));
                if self.host.is_none() {
                    self.warn(format!("{id} needs the extension host, which is not running"));
                }
            }
            (None, Some(command)) => self.run_command(command, false, cx),
            (None, None) if self.view_command(id, false) => {}
            (None, None) => self.warn(format!("Unknown command {id}")),
        }
    }

    /// Palette entries for the commands installed extensions contribute.
    pub fn ext_command_items(&self, query: &str) -> Vec<Item> {
        let query = query.to_lowercase();
        let mut items = Vec::new();
        for extension in self.host_extensions() {
            for command in &extension.manifest.contributes.commands {
                let mut title = extension.localize(command.title.as_deref().unwrap_or(&command.command));
                let info = self.ext_views.contributed.commands.get(&command.command);
                if let Some(info) = info.filter(|i| !i.category.is_empty()) {
                    title = format!("{}: {title}", info.category);
                }
                // One for an element of a tree does nothing without it, and its extension says so.
                if !self.ext_views.contributed.in_palette(&command.command, &|clause| self.when_holds(clause, &[])) {
                    continue;
                }
                if query.is_empty() || title.to_lowercase().contains(&query) || command.command.to_lowercase().contains(&query) {
                    items.push(Item { label: title, detail: extension.display_name(), positions: Vec::new(), action: ItemAction::ExtCommand(command.command.clone()) });
                }
            }
        }
        items.extend(self.view_items(&query));
        items.truncate(30);
        items
    }

    /// Stop the host and start again with the installed extensions (after an install or a crash).
    pub fn restart_host(&mut self) {
        if let Some(mut host) = self.host.take() {
            host.shutdown();
        }
        for doc in 0..self.docs.len() {
            self.docs[doc].ext_diagnostics.clear();
            self.docs[doc].rebuild_diagnostics();
        }
        self.host_state = HostState::default();
        self.refresh_ext_views();
        self.activate_at_startup();
        let ids: Vec<String> = self.docs.iter().filter(|d| !d.readonly).map(language_id_of).collect();
        for id in ids.into_iter().collect::<HashSet<_>>() {
            self.activate_for(ActivationEvent::Language(id));
        }
    }

    /// Work through everything the host has said since the last tick.
    pub fn poll_host(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(host) = self.host.as_mut() else { return false };
        let incoming = host.poll();
        let mut changed = !incoming.is_empty();
        for message in incoming {
            match message {
                Incoming::Notification { method, params } => self.on_host_notification(&method, &params, cx),
                Incoming::Request { id, method, params } => {
                    let result = self.on_host_request(&method, &params, cx);
                    if let Some(host) = self.host.as_ref() {
                        host.respond(id, result);
                    }
                }
                Incoming::Exited(reason) => {
                    self.host = None;
                    let had_work = !self.host_state.active.is_empty();
                    self.host_state = HostState { failed: true, ..HostState::default() };
                    for doc in &mut self.docs {
                        doc.ext_diagnostics.clear();
                        doc.rebuild_diagnostics();
                    }
                    if had_work {
                        self.fail(format!("The extension host stopped ({reason}). Run \"Extensions: Restart Extension Host\"."));
                    }
                    return true;
                }
            }
        }
        // Answers to our own requests.
        let mut still = Vec::new();
        for (rx, kind) in std::mem::take(&mut self.host_state.pending) {
            match rx.try_recv() {
                Ok(result) => {
                    changed = true;
                    self.on_host_answer(kind, result, cx);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => still.push((rx, kind)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        still.append(&mut self.host_state.pending);
        self.host_state.pending = still;
        if self.host_state.ready {
            changed |= self.sync_host_docs();
        }
        changed
    }

    fn on_host_answer(&mut self, kind: Pending, result: Result<Value, String>, cx: &mut Context<Self>) {
        match (kind, result) {
            (Pending::Provide { tag, fallback }, Ok(answer)) => {
                if answer.get("handled").and_then(Value::as_bool) == Some(true) {
                    self.handle_response(tag, answer.get("result").cloned().unwrap_or(Value::Null), cx);
                } else {
                    self.run_fallback(fallback);
                }
            }
            (Pending::Provide { fallback, .. }, Err(error)) => {
                eprintln!("[ext] a language provider request failed: {error}");
                self.run_fallback(fallback);
            }
            (Pending::Init, Ok(_)) => self.host_state.ready = true,
            (Pending::Init, Err(error)) => {
                self.fail(format!("The extension host could not start: {error}"));
                self.host_state.failed = true;
            }
            (Pending::Activate(id), Ok(_)) => {
                self.host_state.activating.remove(&id);
                self.host_state.active.insert(id.clone());
                for command in self.host_state.after_activation.remove(&id).unwrap_or_default() {
                    self.send_command(&command, Vec::new());
                }
            }
            (Pending::Activate(id), Err(error)) => {
                self.host_state.activating.remove(&id);
                self.host_state.after_activation.remove(&id);
                self.fail(format!("Extension {id} failed to start: {error}"));
            }
            (Pending::Children { view, item, epoch }, answer) => self.tree_children(&view, &item, epoch, answer),
            (Pending::Command(_), Ok(_)) => {}
            (Pending::Command(id), Err(error)) => self.fail(format!("{id} failed: {error}")),
        }
    }

    fn on_host_notification(&mut self, method: &str, params: &Value, cx: &mut Context<Self>) {
        let text = |name: &str| params.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
        match method {
            "log" => eprintln!("[ext {}] {}", text("level"), text("text").trim_end()),
            "window.message" => {
                let kind = match text("kind").as_str() {
                    "error" => crate::notices::NoticeKind::Error,
                    "warning" => crate::notices::NoticeKind::Warning,
                    _ => crate::notices::NoticeKind::Info,
                };
                self.notices.push(kind, text("text"));
            }
            "status.update" => {
                let id = text("id");
                let item = ExtStatus {
                    text: strip_codicons(&text("text")),
                    tooltip: params.get("tooltip").and_then(Value::as_str).map(str::to_owned),
                    command: params.get("command").and_then(Value::as_str).map(str::to_owned),
                    alignment: params.get("alignment").and_then(Value::as_u64).unwrap_or(1) as u8,
                    priority: params.get("priority").and_then(Value::as_i64).unwrap_or(0),
                    visible: params.get("visible").and_then(Value::as_bool).unwrap_or(false),
                };
                self.host_state.status.insert(id, item);
            }
            "status.dispose" => {
                self.host_state.status.remove(&text("id"));
            }
            "diagnostics.set" => self.on_host_diagnostics(&text("collection"), params.get("entries")),
            "output.append" => {
                let channel = self.host_state.output.entry(text("channel")).or_default();
                channel.push_str(&text("text"));
                if channel.len() > MAX_OUTPUT_BYTES {
                    let cut = channel.len() - MAX_OUTPUT_BYTES / 2;
                    let boundary = (cut..channel.len()).find(|i| channel.is_char_boundary(*i)).unwrap_or(channel.len());
                    channel.drain(..boundary);
                }
            }
            "output.clear" => {
                self.host_state.output.insert(text("channel"), String::new());
            }
            "output.show" => {
                let name = text("channel");
                let body = self.host_state.output.get(&name).cloned().unwrap_or_default();
                self.open_virtual(&format!("output:{name}"), &format!("Output: {name}"), &body, false, cx);
            }
            "providers.changed" => {
                self.host_state.providers = params.get("kinds").and_then(Value::as_array).map(|k| k.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
            }
            "context.set" => {
                self.host_state.contexts.insert(text("key"), params.get("value").cloned().unwrap_or(Value::Null));
            }
            tree if tree.starts_with("tree.") => self.on_tree_notification(tree, params),
            "commands.registered" => {
                self.host_state.commands.insert(text("id"));
            }
            "commands.unregistered" => {
                self.host_state.commands.remove(&text("id"));
            }
            // The request to start it fails too, which tells the user.
            "extension.error" => eprintln!("[ext] {} failed: {}", text("id"), text("stack")),
            _ => {}
        }
    }

    /// Whether an extension has registered a provider of this kind (and the host is up).
    pub(crate) fn ext_has(&self, kind: &str) -> bool {
        self.host.is_some() && self.host_state.ready && self.host_state.providers.contains(kind)
    }

    /// Send `provide.<kind>` to the host. The documents are brought up to date first (requests and document changes
    /// travel the same ordered channel). False if there is no host to ask.
    pub(crate) fn send_provide(&mut self, kind: &str, params: Value, tag: RequestTag, fallback: Fallback) -> bool {
        self.host_state.last_sync = None;
        self.sync_host_docs();
        let Some(host) = self.host.as_mut() else { return false };
        let rx = host.request(&format!("provide.{kind}"), params);
        self.host_state.pending.push((rx, Pending::Provide { tag, fallback }));
        true
    }

    /// Ask the extension providers of `kind` about the caret's position. False if none could be asked.
    pub(crate) fn ext_provide_at(&mut self, kind: &str, tag: RequestTag, fallback: Fallback) -> bool {
        if !self.ext_has(kind) {
            return false;
        }
        let Some((doc, view)) = self.active_doc().zip(self.active_view()) else { return false };
        let (line, character) = doc.buffer.utf16_point(view.selections.primary().head);
        let params = json!({ "path": doc.path.to_string_lossy(), "line": line, "character": character });
        self.send_provide(kind, params, tag, fallback)
    }

    pub(crate) fn run_fallback(&mut self, fallback: Fallback) {
        match fallback {
            Fallback::At(method, tag) => self.request_at_lsp(&method, tag),
            Fallback::Completion => self.request_completion_lsp(),
            Fallback::Hover(id, line, col) => self.request_hover_lsp(id, line, col),
            Fallback::Format(then_save) => self.format_document_lsp(then_save),
            Fallback::FormatRange => self.format_selection_lsp(),
            Fallback::NoCodeActions => self.finish_code_actions(Vec::new()),
        }
    }

    fn on_host_diagnostics(&mut self, collection: &str, entries: Option<&Value>) {
        let Some(entries) = entries.and_then(Value::as_array) else { return };
        let mut touched = Vec::new();
        for entry in entries {
            let Some(path) = entry.get("path").and_then(Value::as_str).map(PathBuf::from) else { continue };
            let diagnostics: Vec<Diagnostic> = entry.get("diagnostics").and_then(Value::as_array).map(|d| d.iter().filter_map(diagnostic_from_wire).collect()).unwrap_or_default();
            let key = key_of(&path);
            let per_file = self.host_state.diagnostics.entry(collection.to_owned()).or_default();
            if diagnostics.is_empty() {
                per_file.remove(&key);
            } else {
                per_file.insert(key, (path.clone(), diagnostics));
            }
            touched.push(path);
        }
        for path in touched {
            if let Some(ix) = self.doc_index(&path) {
                self.refresh_ext_diagnostics(ix);
            }
        }
    }

    /// Rebuild a document's extension diagnostics from everything extensions published for it.
    pub fn refresh_ext_diagnostics(&mut self, doc_ix: usize) {
        let key = key_of(&self.docs[doc_ix].path);
        let mut collected = Vec::new();
        for per_file in self.host_state.diagnostics.values() {
            if let Some((_, diagnostics)) = per_file.get(&key) {
                collected.extend(diagnostics.iter().cloned());
            }
        }
        let doc = &mut self.docs[doc_ix];
        doc.ext_diagnostics = collected;
        doc.rebuild_diagnostics();
    }

    fn on_host_request(&mut self, method: &str, params: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        match method {
            "workspace.applyEdit" => {
                let files = edits_from_wire(params.get("changes").unwrap_or(&Value::Null));
                if files.is_empty() {
                    return Ok(json!(false));
                }
                self.apply_workspace_edit(files, cx);
                Ok(json!(true))
            }
            "commands.execute" => {
                let id = params.get("id").and_then(Value::as_str).ok_or("a command id is required")?.to_owned();
                if !self.host_state.commands.contains(&id) && Command::from_id(&id).is_none() && !self.host_extensions().iter().any(|e| e.contributes_command(&id)) && !self.view_command(&id, true) {
                    return Err(format!("command '{id}' not found"));
                }
                self.run_ext_command(&id, cx);
                Ok(Value::Null)
            }
            "window.showTextDocument" => {
                let path = PathBuf::from(params.get("path").and_then(Value::as_str).ok_or("a path is required")?);
                self.open_file(&path, None, cx);
                let place = |key: &str| params.get(key).and_then(Value::as_u64).map(|n| n as usize);
                if let Some(line) = place("line") {
                    self.place_caret_utf16(line, place("character").unwrap_or(0));
                }
                Ok(Value::Null)
            }
            "document.save" => {
                let path = PathBuf::from(params.get("path").and_then(Value::as_str).ok_or("a path is required")?);
                let ix = self.doc_index(&path).ok_or("that document is not open")?;
                self.write_doc(ix);
                Ok(json!(true))
            }
            // Settings are not written back from extensions, and URLs are not opened on their say-so.
            "config.update" => Ok(Value::Null),
            "env.openExternal" => Err("Bracer does not open links for extensions".to_owned()),
            other => Err(format!("unsupported request {other}")),
        }
    }

    /// Tell the host about opened, changed, saved and closed documents and the active editor.
    fn sync_host_docs(&mut self) -> bool {
        let due = self.host_state.last_sync.is_none_or(|t| t.elapsed() >= SYNC_INTERVAL);
        if !due || self.host.is_none() {
            return false;
        }
        self.host_state.last_sync = Some(Instant::now());
        let mut sent = false;
        let mut present = HashSet::new();
        for doc in self.docs.iter().filter(|d| !d.readonly) {
            let key = key_of(&doc.path);
            present.insert(key.clone());
            let path = doc.path.to_string_lossy().into_owned();
            let Some(host) = self.host.as_ref() else { break };
            match self.host_state.docs.get_mut(&key) {
                None => {
                    host.notify("doc.open", json!({ "path": path, "languageId": language_id_of(doc), "version": doc.revision + 1, "text": doc.buffer.text() }));
                    self.host_state.docs.insert(key, SentDoc { revision: doc.revision, dirty: doc.dirty, path });
                    sent = true;
                }
                Some(known) => {
                    if known.revision != doc.revision {
                        host.notify("doc.change", json!({ "path": path, "version": doc.revision + 1, "text": doc.buffer.text() }));
                        known.revision = doc.revision;
                        sent = true;
                    }
                    if known.dirty && !doc.dirty {
                        host.notify("doc.save", json!({ "path": path }));
                        sent = true;
                    }
                    known.dirty = doc.dirty;
                }
            }
        }
        let closed: Vec<String> = self.host_state.docs.keys().filter(|k| !present.contains(*k)).cloned().collect();
        for key in closed {
            if let (Some(host), Some(known)) = (self.host.as_ref(), self.host_state.docs.remove(&key)) {
                host.notify("doc.close", json!({ "path": known.path }));
                sent = true;
            }
        }

        // The active editor: which file and where the selections are.
        let active = self.active_view().zip(self.active_doc()).filter(|(_, doc)| !doc.readonly).map(|(view, doc)| {
            let selections: Vec<[usize; 4]> = view
                .selections
                .as_slice()
                .iter()
                .map(|s| {
                    let (al, ac) = doc.buffer.utf16_point(s.anchor);
                    let (hl, hc) = doc.buffer.utf16_point(s.head);
                    [al, ac, hl, hc]
                })
                .collect();
            (key_of(&doc.path), doc.path.to_string_lossy().into_owned(), selections)
        });
        let current = active.as_ref().map(|(key, _, selections)| (key.clone(), selections.clone()));
        if current != self.host_state.editor {
            if let Some(host) = self.host.as_ref() {
                match &active {
                    Some((_, path, selections)) => host.notify("editor.active", json!({ "path": path, "selections": selections })),
                    None => host.notify("editor.active", json!({ "path": null, "selections": [] })),
                }
            }
            self.host_state.editor = current;
            sent = true;
        }
        sent
    }

    /// Let the host see a changed settings.json.
    pub fn host_config_changed(&mut self) {
        self.refresh_ext_config();
        if let Some(host) = self.host.as_ref() {
            host.notify("config.changed", json!({ "settings": self.host_settings() }));
        }
    }

    /// Status bar items of one alignment, in priority order (highest first).
    pub fn ext_status_items(&self, alignment: u8) -> Vec<(&String, &ExtStatus)> {
        let mut items: Vec<_> = self.host_state.status.iter().filter(|(_, s)| s.visible && s.alignment == alignment && !s.text.is_empty()).collect();
        items.sort_by_key(|(_, s)| std::cmp::Reverse(s.priority));
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codicon_references_are_removed_from_status_text() {
        assert_eq!(strip_codicons("$(checklist) 3 TODOs"), "3 TODOs");
        assert_eq!(strip_codicons("a $(sync~spin) b $(git-branch)"), "a b");
        assert_eq!(strip_codicons("cost $5 (est)"), "cost $5 (est)");
        assert_eq!(strip_codicons("$( not an icon )"), "$( not an icon )");
        assert_eq!(strip_codicons("$(unterminated"), "$(unterminated");
        assert_eq!(strip_codicons(""), "");
    }

    #[test]
    fn files_that_start_an_extension_are_found() {
        let root = std::env::temp_dir().join(format!("forge-found-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sub/.vscode")).unwrap();
        std::fs::write(root.join("sub/Makefile"), "").unwrap();
        let all = ["**/makefile", "Makefile", "sub/.vscode", "*.sln"].map(str::to_owned);
        let mut found = patterns_found(std::slice::from_ref(&root), all.into_iter().collect());
        found.sort();
        assert_eq!(found, ["**/makefile", "sub/.vscode"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn markdown_marks_are_left_out_of_plain_words() {
        assert_eq!(strip_marks("## A **bold** `x`\n\n---\n$(book) see [the docs](https://a.b/c) and [this]"), "A bold x\nsee the docs and [this]");
    }

    #[test]
    fn diagnostics_arrive_with_their_severity_and_source() {
        let d = diagnostic_from_wire(&json!({ "range": [1, 2, 3, 4], "message": "bad", "severity": 1, "source": "lint", "code": null })).unwrap();
        assert_eq!((d.range.start.line, d.range.start.character, d.range.end.line, d.range.end.character), (1, 2, 3, 4));
        assert_eq!((d.severity, d.message.as_str(), d.source.as_deref()), (Severity::Warning, "bad", Some("lint")));
        assert_eq!(diagnostic_from_wire(&json!({ "range": [0, 0, 0, 1], "message": "m" })).unwrap().severity, Severity::Error, "the default");
        assert_eq!(diagnostic_from_wire(&json!({ "range": [0, 0, 0, 1], "message": "m", "severity": 3 })).unwrap().severity, Severity::Hint);
        assert!(diagnostic_from_wire(&json!({ "range": [0, 0, 0], "message": "m" })).is_none());
        assert!(diagnostic_from_wire(&json!({ "range": [0, 0, 0, 1] })).is_none());
        assert!(diagnostic_from_wire(&json!({ "range": [-1, 0, 0, 1], "message": "m" })).is_none(), "negative positions are rejected");
    }

    #[test]
    fn edits_are_read_per_file_and_bad_entries_are_dropped() {
        let files = edits_from_wire(&json!([
            { "path": "C:/a.txt", "edits": [{ "range": [1, 0, 1, 4], "newText": "DONE" }, { "range": [9], "newText": "x" }, { "newText": "no range" }] },
            { "edits": [] },
            { "path": "C:/b.txt", "edits": [] }
        ]));
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].0, PathBuf::from("C:/a.txt"));
        assert_eq!(files[0].1.len(), 1);
        assert_eq!(files[0].1[0].new_text, "DONE");
        assert!(edits_from_wire(&json!("nope")).is_empty());
    }

    #[test]
    fn paths_that_differ_only_by_case_or_slashes_share_a_key_on_windows() {
        if cfg!(windows) {
            assert_eq!(key_of(Path::new("C:\\Users\\A\\x.txt")), key_of(Path::new("c:/users/a/X.TXT")));
        }
        assert_ne!(key_of(Path::new("/a/b")), key_of(Path::new("/a/c")));
    }
}
