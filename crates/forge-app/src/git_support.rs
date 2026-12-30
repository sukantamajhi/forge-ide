//! Source control: runs git on background threads and keeps the editor's view of the
//! repository (status, HEAD contents, change gutters, diff tabs) up to date.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use forge_core::commands::Command;
use forge_core::fileops;
use forge_core::git::{self, relative_path, Branch};
use forge_core::gutter::line_changes;
use forge_syntax::Syntax;
use forge_text::{Buffer, Selection, SelectionSet};
use gpui::Context;

use crate::workspace::{Doc, Focus, GitMsg, GitState, OverlayKind, SidebarView, View, Workspace};

/// How often status is re-read to notice changes made outside the editor.
const AUTO_REFRESH: Duration = Duration::from_secs(4);
/// How many folder levels below an open folder are searched for repositories of their own.
const NESTED_DEPTH: usize = 2;

/// Present-tense title shown in the status bar while an operation runs.
fn job_title(label: &str) -> &'static str {
    match label {
        "pull" => "Pulling…",
        "sync" => "Synchronizing…",
        "push" => "Pushing…",
        "publish" => "Publishing branch…",
        "fetch" => "Fetching…",
        "commit" => "Committing…",
        "checkout" | "branch" => "Switching branch…",
        "stash" | "stash-pop" => "Stashing…",
        "rebase" => "Rebasing…",
        "rebase-abort" | "merge-abort" => "Aborting…",
        "merge" => "Merging…",
        "hunk" | "stage" | "unstage" => "Updating the index…",
        "cherry-pick" => "Cherry-picking…",
        "revert" => "Reverting…",
        "submodules" => "Updating submodules…",
        "worktree" => "Updating worktrees…",
        "init" => "Initializing…",
        _ => "Working…",
    }
}

impl Workspace {
    /// The folders to look for repositories in: the workspace folders.
    fn git_scan_folders(&self) -> Vec<PathBuf> {
        self.tree.roots()
    }

    /// Look for the repositories of the open folders: the one around each, and the ones inside them. Asking git takes two
    /// process starts (about 90 ms), so it happens on a thread and the Source Control view fills in a moment after the window shows.
    pub fn init_git(&mut self) {
        let (folders, tx) = (self.git_scan_folders(), self.git_tx.clone());
        std::thread::spawn(move || {
            let mut repos: Vec<PathBuf> = Vec::new();
            if git::is_available() {
                let mut add = |path: PathBuf| {
                    if !repos.iter().any(|r| crate::workspace::same_path(r, &path)) {
                        repos.push(path);
                    }
                };
                for folder in &folders {
                    if let Some(around) = git::discover(folder) {
                        add(around);
                    }
                    for inside in git::discover_nested(folder, NESTED_DEPTH) {
                        add(inside);
                    }
                }
            }
            let _ = tx.send(GitMsg::Repos { folders, repos });
        });
    }

    fn new_repo_state(root: PathBuf) -> GitState {
        GitState {
            root,
            status: Default::default(),
            refreshing: false,
            refresh_wanted: true,
            last_refresh: Instant::now(),
            head: HashMap::new(),
            head_pending: HashSet::new(),
            epoch: 0,
            decor: HashMap::new(),
            job: None,
            job_started: None,
            cancel: None,
            message: String::new(),
        }
    }

    /// Use these repositories. The one that was active stays active if it is still there, else the first one is.
    fn open_repos(&mut self, roots: Vec<PathBuf>) {
        let wanted = self.git.as_ref().map(|g| g.root.clone());
        let mut old: Vec<GitState> = self.git.take().into_iter().chain(self.other_repos.drain(..)).collect();
        let mut all: Vec<GitState> = roots
            .into_iter()
            .map(|root| match old.iter().position(|g| crate::workspace::same_path(&g.root, &root)) {
                Some(at) => old.remove(at),
                None => Self::new_repo_state(root),
            })
            .collect();
        if all.is_empty() {
            return;
        }
        let first = wanted.and_then(|w| all.iter().position(|g| crate::workspace::same_path(&g.root, &w))).unwrap_or(0);
        self.git = Some(all.remove(first));
        self.other_repos = all;
    }

    /// Every repository, active first.
    pub fn repos(&self) -> impl Iterator<Item = &GitState> {
        self.git.iter().chain(self.other_repos.iter())
    }

    pub(crate) fn repo_mut(&mut self, root: &Path) -> Option<&mut GitState> {
        if self.git.as_ref().is_some_and(|g| crate::workspace::same_path(&g.root, root)) {
            return self.git.as_mut();
        }
        self.other_repos.iter_mut().find(|g| crate::workspace::same_path(&g.root, root))
    }

    /// Make the repository at `root` the active one, taking its commit message along.
    pub fn activate_repo(&mut self, root: &Path) {
        if self.git.as_ref().is_none_or(|g| crate::workspace::same_path(&g.root, root)) {
            return;
        }
        let Some(at) = self.other_repos.iter().position(|g| crate::workspace::same_path(&g.root, root)) else { return };
        let mut next = self.other_repos.remove(at);
        if let Some(mut current) = self.git.take() {
            current.message = self.scm_message.text().to_owned();
            self.other_repos.push(current);
        }
        self.scm_message.set_text(&std::mem::take(&mut next.message));
        self.git = Some(next);
        self.scm_selected.clear();
        self.scm_anchor = None;
    }

    /// The repository a path is in: the innermost one when repositories are nested.
    pub fn repo_root_of(&self, path: &Path) -> Option<PathBuf> {
        self.repos().filter(|g| relative_path(&g.root, path).is_some()).max_by_key(|g| g.root.as_os_str().len()).map(|g| g.root.clone())
    }

    /// Make the repository of `path` the active one, so the commands that follow act on it.
    pub fn activate_repo_of(&mut self, path: &Path) {
        if let Some(root) = self.repo_root_of(path) {
            self.activate_repo(&root);
        }
    }

    pub fn git_request_refresh(&mut self) {
        for g in self.git.iter_mut().chain(self.other_repos.iter_mut()) {
            g.refresh_wanted = true;
        }
    }

    /// Ask for the status of every repository that is due for it.
    fn start_status(&mut self) {
        let tx = self.git_tx.clone();
        for g in self.git.iter_mut().chain(self.other_repos.iter_mut()) {
            if g.refreshing || !(g.refresh_wanted || g.last_refresh.elapsed() > AUTO_REFRESH) {
                continue;
            }
            g.refreshing = true;
            g.refresh_wanted = false;
            g.last_refresh = Instant::now();
            let (root, tx) = (g.root.clone(), tx.clone());
            std::thread::spawn(move || {
                let result = git::status(&root);
                let _ = tx.send(GitMsg::Status { root, result });
            });
        }
    }

    /// Run a mutating git operation off the UI thread; its result arrives as [`GitMsg::Done`].
    pub fn git_job(&mut self, label: &str, f: impl FnOnce(&Path) -> Result<String, String> + Send + 'static) {
        let Some(g) = self.git.as_mut() else {
            self.set_status("This folder is not a git repository");
            return;
        };
        if let Some(running) = &g.job {
            let running = running.clone();
            self.set_status(format!("Waiting for the running operation: {running}"));
            return;
        }
        g.job = Some(job_title(label).to_owned());
        g.job_started = Some(Instant::now());
        let control = git::JobControl::new();
        g.cancel = Some(control.clone());
        let (root, tx, label) = (g.root.clone(), self.git_tx.clone(), label.to_owned());
        std::thread::spawn(move || {
            let result = git::with_job(&control, || f(&root));
            // Whatever the command reported after it was stopped, the user cancelled it.
            let result = if control.is_cancelled() { Err("cancelled".to_owned()) } else { result };
            let _ = tx.send(GitMsg::Done { root, label, result });
        });
    }

    pub(crate) fn git_background<T: Send + 'static>(&self, make: impl FnOnce(&Path) -> T + Send + 'static, wrap: impl FnOnce(T) -> GitMsg + Send + 'static) {
        let Some(g) = self.git.as_ref() else { return };
        let (root, tx) = (g.root.clone(), self.git_tx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(wrap(make(&root)));
        });
    }

    /// Drain results and refresh on a timer. True if anything changed.
    pub fn git_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.git_rx.try_recv() {
            changed = true;
            self.handle_git_msg(msg, cx);
        }
        // While an operation runs, repaint every tick so its progress animates; and once a result's
        // colour is due to fade, once more.
        if self.repos().any(|g| g.job.is_some()) || self.ai_pending || (self.status_kind != crate::workspace::StatusKind::Info && self.status_at.elapsed().as_secs() == 10) {
            changed = true;
        }
        changed |= self.poll_askpass();
        self.follow_git_panels();
        self.start_status();
        changed
    }

    /// Show a question git asked (a username, password or passphrase), and tell git "no" when it is dismissed.
    fn poll_askpass(&mut self) -> bool {
        let mut changed = false;
        let showing = matches!(self.overlay.as_ref().map(|o| &o.kind), Some(OverlayKind::GitCredential(_)));
        if self.askpass_pending.is_some() && !showing {
            if let Some(reply) = self.askpass_pending.take() {
                let _ = reply.send(None);
            }
            changed = true;
        }
        if self.askpass_pending.is_none() {
            if let Some(request) = self.askpass_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.askpass_pending = Some(request.reply);
                self.open_overlay(OverlayKind::GitCredential(request.prompt), "");
                changed = true;
            }
        }
        changed
    }

    /// Open `path` (a submodule or worktree) in a new Bracer window: this program, started on that folder.
    pub fn open_in_new_window(&mut self, path: &Path) {
        if !path.is_dir() {
            self.set_status(format!("{} does not exist yet (initialise the submodule first)", path.display()));
            return;
        }
        let started = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(path).spawn());
        match started {
            Ok(_) => self.set_status(format!("Opened {} in a new window", path.display())),
            Err(e) => self.set_status(format!("Could not open a new window: {e}")),
        }
    }

    /// Stop the running git operation (a pull waiting on the network, a stuck rebase).
    pub fn git_cancel(&mut self) {
        let Some(control) = self.git.as_ref().and_then(|g| g.cancel.clone()) else {
            self.set_status("No git operation is running");
            return;
        };
        control.cancel();
        if let Some(reply) = self.askpass_pending.take() {
            let _ = reply.send(None);
            if matches!(self.overlay.as_ref().map(|o| &o.kind), Some(OverlayKind::GitCredential(_))) {
                self.overlay = None;
            }
        }
        self.set_status("Cancelling...");
    }

    fn handle_git_msg(&mut self, msg: GitMsg, cx: &mut Context<Self>) {
        match msg {
            GitMsg::Repos { folders, repos } => {
                // An answer for folders that are no longer the open ones is dropped.
                let open = self.git_scan_folders();
                if folders.len() == open.len() && folders.iter().zip(&open).all(|(a, b)| crate::workspace::same_path(a, b)) {
                    self.open_repos(repos);
                }
            }
            GitMsg::Status { root, result: Ok(status) } => self.apply_status(&root, status),
            GitMsg::Status { root, result: Err(_) } => {
                if let Some(g) = self.repo_mut(&root) {
                    g.refreshing = false;
                }
            }
            GitMsg::Head { root, path, content } => {
                if let Some(g) = self.repo_mut(&root) {
                    g.head_pending.remove(&path);
                    g.head.insert(path, content);
                    g.epoch += 1;
                }
            }
            GitMsg::Done { root, label, result } => {
                if let Some(g) = self.repo_mut(&root) {
                    g.job = None;
                    g.job_started = None;
                    g.cancel = None;
                    g.head.clear();
                    g.head_pending.clear();
                    g.epoch += 1;
                    g.refresh_wanted = true;
                }
                match result {
                    Ok(message) => {
                        if label == "commit" {
                            // The message that was committed belongs to `root`, whichever repository is active now.
                            if self.git.as_ref().is_some_and(|a| crate::workspace::same_path(&a.root, &root)) {
                                self.scm_message.set_text("");
                            } else if let Some(g) = self.repo_mut(&root) {
                                g.message.clear();
                            }
                        }
                        if label == "init" {
                            self.init_git();
                        }
                        self.set_result(if message.is_empty() { "Done".to_owned() } else { message }, true);
                    }
                    Err(error) if error == "cancelled" => self.set_status(format!("Cancelled{}", if label.is_empty() { String::new() } else { format!(": {label}") })),
                    Err(error) => self.set_result(format!("Git {}failed: {error}", if label.is_empty() { String::new() } else { format!("{label} ") }), false),
                }
                // Staging a hunk changes what every open diff shows.
                self.refresh_open_diffs(cx);
                self.refresh_git_panels();
                // Checkout, pull, stash and discard rewrite files under the open tabs.
                self.reload_clean_docs();
                self.tree.refresh();
                self.file_index = None;
            }
            GitMsg::Diff { key, title, result } => match result {
                Ok(text) => {
                    if self.diff_preview.take().is_some_and(|k| k == key) {
                        self.as_preview(cx, move |this, cx| this.open_virtual(&key, &title, &text, true, cx));
                    } else {
                        self.open_virtual(&key, &title, &text, true, cx);
                        // Opened on purpose (a double-click, a menu, a command): the tab stays.
                        if let Some((g, vi)) = self.active_ix() {
                            self.keep_open(g, vi);
                        }
                    }
                }
                Err(error) => self.set_status(format!("Git: {error}")),
            },
            GitMsg::DiffRefresh { key, title, result } => {
                if let Ok(text) = result {
                    self.replace_virtual(&key, &title, &text);
                }
            }
            GitMsg::PickCommits(Ok(list)) => {
                self.pick_commits = list;
                self.refresh_overlay();
            }
            GitMsg::Submodules(Ok(list)) => {
                self.submodules = list;
                self.refresh_overlay();
            }
            GitMsg::Worktrees(Ok(list)) => {
                self.worktrees = list;
                self.refresh_overlay();
            }
            GitMsg::PickCommits(Err(e)) | GitMsg::Submodules(Err(e)) | GitMsg::Worktrees(Err(e)) => {
                self.overlay = None;
                self.set_status(format!("Git: {e}"));
            }
            GitMsg::RebasePlan { base, label, result } => match result {
                Ok(items) if items.is_empty() => self.set_status("There are no commits above that one to rebase"),
                Ok(items) => self.open_rebase_page(base, label, items),
                Err(e) => self.set_status(format!("Git: {e}")),
            },
            GitMsg::ConflictBases { rel, result } => self.set_conflict_bases(&rel, result),
            GitMsg::Graph(result) => self.set_graph(result),
            GitMsg::Timeline { rel, result } => self.set_timeline(rel, result),
            GitMsg::AiMessage(result) => {
                self.ai_pending = false;
                match result {
                    Ok(message) => {
                        self.scm_message.set_text(&message);
                        self.sidebar_visible = true;
                        self.sidebar_view = SidebarView::Git;
                        self.focus = Focus::Scm;
                        self.set_result("Generated a commit message. Edit it if needed, then press Enter to commit.", true);
                    }
                    Err(error) => {
                        // A rejected key is forgotten so the next try asks for a new one.
                        let lower = error.to_ascii_lowercase();
                        let rejected = ["api key", "auth key", "invalid key", "unauthorized", "authentication"].iter().any(|w| lower.contains(w));
                        if rejected {
                            self.ai_key = None;
                            let _ = forge_core::ai::forget_saved_key(self.settings.ai_provider);
                        }
                        let hint = if rejected { " The saved key was removed; run the command again to enter a new one." } else { "" };
                        self.set_result(format!("AI commit message failed: {}.{hint}", error.trim_end_matches('.')), false);
                    }
                }
            }
            GitMsg::Branches(Ok(list)) => {
                self.branches = list;
                self.refresh_overlay();
            }
            GitMsg::History(Ok(list)) => {
                self.history = list;
                self.refresh_overlay();
            }
            GitMsg::Branches(Err(e)) | GitMsg::History(Err(e)) => {
                self.overlay = None;
                self.set_status(format!("Git: {e}"));
            }
            GitMsg::Blame(Ok(b)) => self.set_status(if b.uncommitted {
                "Not committed yet".to_owned()
            } else {
                format!("{}, {} • {} ({})", b.author, b.when, b.summary, b.hash)
            }),
            GitMsg::Blame(Err(e)) => self.set_status(format!("Git: {e}")),
        }
    }

    fn apply_status(&mut self, root: &Path, status: git::Status) {
        let Some(g) = self.repo_mut(root) else { return };
        g.refreshing = false;
        if g.status.head != status.head || g.status.branch != status.branch {
            g.head.clear();
            g.head_pending.clear();
        }
        if g.status != status {
            g.epoch += 1;
        }
        g.decor.clear();
        for change in &status.changes {
            let abs = g.root.join(&change.path);
            for ancestor in abs.ancestors().skip(1) {
                if ancestor.starts_with(&g.root) && ancestor != g.root {
                    g.decor.entry(ancestor.to_path_buf()).or_insert('•');
                } else {
                    break;
                }
            }
            g.decor.insert(abs, change.letter());
        }
        g.status = status;
    }

    /// Recompute a document's change gutter if its text or the repository state changed.
    pub fn ensure_gutter(&mut self, doc_ix: usize) {
        // The repository the file is in (the innermost when they are nested); the active one is `self.git`.
        let owner = {
            let path = &self.docs[doc_ix].path;
            let inside = |g: &GitState| relative_path(&g.root, path).is_some().then_some(g.root.as_os_str().len());
            let active = self.git.as_ref().and_then(|g| inside(g).map(|n| (0, n)));
            let others = self.other_repos.iter().enumerate().filter_map(|(i, g)| inside(g).map(|n| (i + 1, n)));
            active.into_iter().chain(others).max_by_key(|&(_, n)| n).map(|(i, _)| i)
        };
        let Some(owner) = owner else {
            let doc = &mut self.docs[doc_ix];
            if !doc.gutter.is_empty() {
                doc.gutter.clear();
            }
            return;
        };
        let git = if owner == 0 { self.git.as_mut().expect("owner 0 is the active repository") } else { &mut self.other_repos[owner - 1] };
        let doc = &mut self.docs[doc_ix];
        if doc.readonly {
            return;
        }
        let key = (doc.revision, git.epoch);
        if doc.gutter_key == key {
            return;
        }
        let Some(rel) = relative_path(&git.root, &doc.path) else {
            doc.gutter.clear();
            doc.gutter_key = key;
            return;
        };
        match git.head.get(&doc.path) {
            None => {
                if git.head_pending.insert(doc.path.clone()) {
                    let (root, tx, path) = (git.root.clone(), self.git_tx.clone(), doc.path.clone());
                    std::thread::spawn(move || {
                        let content = git::show_head(&root, &rel).ok().flatten();
                        let _ = tx.send(GitMsg::Head { root, path, content });
                    });
                }
            }
            Some(head) => {
                let text = doc.buffer.text();
                let in_status = git.status.changes.iter().any(|c| c.path == rel);
                doc.gutter = match head {
                    Some(old) => line_changes(old, &text),
                    // A new file shows as entirely added; an ignored one shows nothing.
                    None if in_status => line_changes("", &text),
                    None => Vec::new(),
                };
                doc.gutter_key = key;
            }
        }
    }

    /// Re-read open, unmodified files whose content changed on disk.
    pub fn reload_clean_docs(&mut self) {
        for ix in 0..self.docs.len() {
            let doc = &self.docs[ix];
            if doc.dirty || doc.readonly {
                continue;
            }
            let Ok(bytes) = std::fs::read(&doc.path) else { continue };
            let Some((text, bom)) = crate::workspace::decode_utf8(bytes) else { continue };
            if text == doc.buffer.text() {
                // Only the byte-order mark may have changed.
                self.docs[ix].bom = bom;
                continue;
            }
            let (language, was_open, path) = (doc.language, doc.lsp_open, doc.path.clone());
            let doc = &mut self.docs[ix];
            doc.buffer = Buffer::new(&text);
            doc.bom = bom;
            // A fresh tree: the old one describes text that no longer exists.
            doc.syntax = language.and_then(Syntax::new).map(|mut s| {
                s.parse(doc.buffer.rope(), &[]);
                s
            });
            doc.revision += 1;
            if let Some(tm) = doc.tm.as_mut() {
                tm.reset();
            }
            doc.set_lsp_diagnostics(Vec::new());
            doc.lsp_open = false;
            if let (Some(language), true) = (language, was_open) {
                self.lsp.did_close(language, &path);
                self.attach_lsp(ix);
            }
            let len = self.docs[ix].buffer.len_chars();
            for (g, vi) in self.views_of(ix).collect::<Vec<_>>() {
                let view = &mut self.groups[g].views[vi];
                let head = view.selections.primary().head.min(len);
                view.selections = SelectionSet::single(Selection::caret(head));
                view.folds_revision = u64::MAX;
            }
        }
    }

    /// Show generated text (a diff or commit) in a read-only tab, replacing an earlier one with the same key.
    pub fn open_virtual(&mut self, key: &str, title: &str, text: &str, diff: bool, cx: &mut Context<Self>) {
        let path = PathBuf::from(format!("git:{key}"));
        // A new diff starts with nothing picked.
        *self.diff_cache.borrow_mut() = None;
        self.diff_selected.clear();
        let doc = Doc::new_virtual(path.clone(), title, text, diff);
        let ix = match self.doc_index(&path) {
            Some(ix) => {
                self.docs[ix] = doc;
                for (g, vi) in self.views_of(ix).collect::<Vec<_>>() {
                    let view = &mut self.groups[g].views[vi];
                    view.selections = SelectionSet::single(Selection::caret(0));
                    view.folds_revision = u64::MAX;
                }
                ix
            }
            None => {
                self.docs.push(doc);
                self.docs.len() - 1
            }
        };
        let group = self.focused_group;
        match self.groups[group].views.iter().position(|v| v.doc == ix) {
            Some(vi) => self.groups[group].active = vi,
            None => {
                self.groups[group].views.push(View::new(ix));
                self.groups[group].active = self.groups[group].views.len() - 1;
            }
        }
        self.focus = Focus::Editor;
        cx.notify();
    }

    pub fn git_open_diff(&mut self, rel: String, staged: bool, untracked: bool) {
        self.open_diff(rel, staged, untracked, false);
    }

    /// As [`Self::git_open_diff`], but in a replaceable tab (a single click on a change).
    pub fn git_open_diff_preview(&mut self, rel: String, staged: bool, untracked: bool) {
        self.open_diff(rel, staged, untracked, self.settings.enable_preview);
    }

    fn open_diff(&mut self, rel: String, staged: bool, untracked: bool, preview: bool) {
        let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
        let state = if staged { "Staged" } else if untracked { "New" } else { "Working Tree" };
        let key = format!("diff:{state}:{rel}");
        let title = format!("{name} ({state})");
        if preview {
            self.diff_preview = Some(key.clone());
        }
        self.git_background(move |root| git::diff_text(root, &rel, staged, untracked), move |result| GitMsg::Diff { key, title, result });
    }

    /// The changes in the order the list shows them (staged first), as (path, staged).
    pub fn scm_file_rows(&self) -> Vec<(String, bool)> {
        let Some(git) = self.git.as_ref() else { return Vec::new() };
        let mut rows = Vec::new();
        if self.scm_staged_open {
            rows.extend(git.status.staged().map(|c| (c.path.clone(), true)));
        }
        if self.scm_changes_open {
            rows.extend(git.status.unstaged().map(|c| (c.path.clone(), false)));
        }
        rows
    }

    /// What an action on the row `(rel, staged)` applies to: every picked change of the same kind when the row is
    /// one of several picked, else just the row.
    pub fn scm_targets(&self, rel: &str, staged: bool) -> Vec<String> {
        let present = self.scm_file_rows();
        let picked: Vec<String> = self.scm_selected.iter().filter(|(r, s)| *s == staged && present.contains(&(r.clone(), *s))).map(|(r, _)| r.clone()).collect();
        if picked.len() > 1 && picked.iter().any(|r| r == rel) {
            picked
        } else {
            vec![rel.to_owned()]
        }
    }

    pub fn scm_stage_many(&mut self, rels: Vec<String>) {
        let n = rels.len();
        self.git_job("stage", move |r| git::stage(r, &rels).map(|_| if n == 1 { "Staged".to_owned() } else { format!("Staged {n} files") }));
    }

    pub fn scm_unstage_many(&mut self, rels: Vec<String>) {
        let n = rels.len();
        self.git_job("unstage", move |r| git::unstage(r, &rels).map(|_| if n == 1 { "Unstaged".to_owned() } else { format!("Unstaged {n} files") }));
    }

    /// Ask before discarding the changes of one or several files.
    pub fn scm_confirm_discard_many(&mut self, rels: Vec<String>) {
        let files: Vec<(String, bool)> = rels
            .into_iter()
            .map(|rel| {
                let untracked = self.git.as_ref().is_some_and(|g| g.status.changes.iter().any(|c| c.path == rel && c.untracked));
                (rel, untracked)
            })
            .collect();
        match files.len() {
            0 => {}
            1 => self.scm_confirm_discard(files[0].0.clone(), files[0].1),
            _ => self.open_overlay(OverlayKind::ConfirmDiscardMany { files }, ""),
        }
    }

    /// Discard Changes on everything that is not staged.
    pub fn scm_discard_all(&mut self) {
        let rels: Vec<String> = self.git.as_ref().map(|g| g.status.unstaged().map(|c| c.path.clone()).collect()).unwrap_or_default();
        if rels.is_empty() {
            self.set_status("There are no changes to discard");
        } else {
            self.scm_confirm_discard_many(rels);
        }
    }

    pub fn finish_discard_many(&mut self, files: &[(String, bool)]) {
        let Some(root) = self.git.as_ref().map(|g| g.root.clone()) else { return };
        // Untracked files cannot be restored by git, so they go to the Recycle Bin.
        let mut trashed = 0;
        for (rel, _) in files.iter().filter(|(_, untracked)| *untracked) {
            match fileops::move_to_trash(&root.join(rel)) {
                Ok(()) => trashed += 1,
                Err(e) => {
                    self.set_status(e);
                    return;
                }
            }
        }
        let tracked: Vec<String> = files.iter().filter(|(_, untracked)| !*untracked).map(|(r, _)| r.clone()).collect();
        let total = files.len();
        if tracked.is_empty() {
            self.git_request_refresh();
            self.tree.refresh();
            self.set_status(format!("Moved {trashed} untracked file{} to the {}", if trashed == 1 { "" } else { "s" }, fileops::TRASH));
        } else {
            if trashed > 0 {
                self.tree.refresh();
            }
            self.git_job("discard", move |r| git::discard(r, &tracked).map(|_| format!("Discarded changes in {total} files")));
        }
        self.scm_selected.clear();
    }

    pub fn active_rel(&self) -> Option<String> {
        let doc = self.active_doc()?;
        if doc.readonly {
            return None;
        }
        relative_path(&self.git.as_ref()?.root, &doc.path)
    }

    pub fn scm_stage(&mut self, rel: String) {
        self.git_job("stage", move |r| git::stage(r, &[rel]).map(|_| "Staged".to_owned()));
    }

    pub fn scm_unstage(&mut self, rel: String) {
        self.git_job("unstage", move |r| git::unstage(r, &[rel]).map(|_| "Unstaged".to_owned()));
    }

    pub fn scm_confirm_discard(&mut self, rel: String, untracked: bool) {
        self.open_overlay(OverlayKind::ConfirmDiscard { rel, untracked }, "");
    }

    pub fn finish_discard(&mut self, rel: &str, untracked: bool) {
        let Some(root) = self.git.as_ref().map(|g| g.root.clone()) else { return };
        if untracked {
            // Untracked files cannot be restored by git, so they go to the Recycle Bin.
            match fileops::move_to_trash(&root.join(rel)) {
                Ok(()) => {
                    self.git_request_refresh();
                    self.tree.refresh();
                    self.set_status(format!("Moved {rel} to the {}", fileops::TRASH));
                }
                Err(e) => self.set_status(e),
            }
        } else {
            let rel = rel.to_owned();
            self.git_job("discard", move |r| git::discard(r, &[rel]).map(|_| "Discarded changes".to_owned()));
        }
    }

    pub fn git_commit(&mut self, all: bool) {
        let message = self.scm_message.text().trim().to_owned();
        if message.is_empty() {
            self.sidebar_visible = true;
            self.sidebar_view = SidebarView::Git;
            self.focus = Focus::Scm;
            self.set_status("Enter a commit message, then press Enter");
            return;
        }
        let Some(g) = self.git.as_ref() else { return };
        if !all && g.status.staged().next().is_none() {
            self.set_status("There are no staged changes to commit. Stage changes first, or use Git: Commit All.");
            return;
        }
        self.git_job("commit", move |r| git::commit(r, &message, all));
    }

    /// Ask the model for a commit subject describing the staged changes. Only the staged diff
    /// (minus lock files and likely secrets) and the last few commit subjects are sent.
    pub fn git_generate_message(&mut self) {
        self.sidebar_visible = true;
        self.sidebar_view = SidebarView::Git;
        if self.ai_pending {
            self.set_status("Already generating a commit message");
            return;
        }
        if self.git.as_ref().is_none_or(|g| g.status.staged().next().is_none()) {
            self.set_status("There are no staged changes to describe. Stage changes first.");
            return;
        }
        // An environment variable wins, then the key typed this session, then the one saved
        // (encrypted) by an earlier session. Only when there is none is the user asked.
        let provider = self.settings.ai_provider;
        if self.ai_key.is_none() {
            self.ai_key = forge_core::ai::load_saved_key(provider);
        }
        let Some(key) = forge_core::ai::api_key(provider).or_else(|| self.ai_key.clone()) else {
            self.open_overlay(OverlayKind::AiKey, "");
            return;
        };
        let model = self.settings.active_ai_model().to_owned();
        self.ai_pending = true;
        self.set_status(format!("Generating a commit message with {model}: the staged diff is sent to the {} API...", provider.label()));
        self.git_background(
            move |root| {
                let diff = git::staged_diff(root)?;
                if diff.trim().is_empty() {
                    return Err("only lock files or secret-like files are staged, so there is nothing to describe".to_owned());
                }
                let recent: Vec<String> = git::log(root, None, 10).map(|log| log.into_iter().map(|c| c.subject).collect()).unwrap_or_default();
                forge_core::ai::generate_commit_message(provider, &key, &model, &diff, &recent)
            },
            GitMsg::AiMessage,
        );
    }

    /// Drop the key from memory and delete the saved copy.
    pub fn forget_ai_key(&mut self) {
        self.ai_key = None;
        let provider = self.settings.ai_provider;
        self.set_status(match forge_core::ai::forget_saved_key(provider) {
            Ok(()) => format!("The saved {} API key was removed", provider.label()),
            Err(error) => error,
        });
    }

    pub fn git_request_branches(&mut self) {
        self.git_background(git::branches, GitMsg::Branches);
    }

    pub fn git_request_history(&mut self, rel: Option<String>) {
        self.history_path = rel.clone();
        self.git_background(move |root| git::log(root, rel.as_deref(), 200), GitMsg::History);
    }

    pub fn git_checkout_branch(&mut self, branch: Branch) {
        self.git_job("checkout", move |r| git::checkout(r, &branch).map(|_| format!("Switched to {}", branch.name)));
    }

    pub fn git_show_commit(&mut self, index: usize) {
        let Some(commit) = self.history.get(index).cloned() else { return };
        let rel = self.history_path.clone();
        let short: String = commit.hash.chars().take(8).collect();
        let key = format!("commit:{short}:{}", rel.clone().unwrap_or_default());
        let title = format!("{short} {}", commit.subject.chars().take(40).collect::<String>());
        self.git_background(move |root| git::show_commit(root, &commit.hash, rel.as_deref()), move |result| GitMsg::Diff { key, title, result });
    }

    pub fn run_git_command(&mut self, command: Command, cx: &mut Context<Self>) {
        use Command::*;
        if self.git.is_none() && !matches!(command, GitInit | ShowGit) {
            self.set_status("This folder is not a git repository. Run Git: Initialize Repository.");
            return;
        }
        match command {
            ShowGit => {
                self.sidebar_visible = true;
                self.sidebar_view = SidebarView::Git;
                self.focus = Focus::Scm;
            }
            GitRefresh => {
                self.git_request_refresh();
                self.set_status("Refreshing git status");
            }
            GitInit => {
                if self.git.is_some() {
                    self.set_status("This folder is already a git repository");
                } else if !git::is_available() {
                    self.set_status("git was not found on PATH");
                } else {
                    // `git_job` needs an existing repository, so initialise directly.
                    let (root, tx) = (self.root().to_path_buf(), self.git_tx.clone());
                    std::thread::spawn(move || {
                        let result = git::init(&root).map(|_| "Initialized an empty repository".to_owned());
                        let _ = tx.send(GitMsg::Done { root: PathBuf::new(), label: "init".to_owned(), result });
                    });
                }
            }
            GitDiscardAll => self.scm_discard_all(),
            GitStageAll => self.git_job("stage", |r| git::stage(r, &[".".to_owned()]).map(|_| "Staged all changes".to_owned())),
            GitUnstageAll => self.git_job("unstage", |r| git::unstage(r, &[".".to_owned()]).map(|_| "Unstaged all changes".to_owned())),
            GitStageFile | GitUnstageFile | GitDiscardFile | GitOpenChanges | GitFileHistory | GitBlame => {
                // The file may be in another repository than the active one: act on its own.
                if let Some(path) = self.active_doc().filter(|d| !d.readonly).map(|d| d.path.clone()) {
                    self.activate_repo_of(&path);
                }
                let Some(rel) = self.active_rel() else {
                    self.set_status("The current editor is not a file in this repository");
                    return;
                };
                match command {
                    GitStageFile => self.scm_stage(rel),
                    GitUnstageFile => self.scm_unstage(rel),
                    GitDiscardFile => {
                        let untracked = self.git.as_ref().is_some_and(|g| g.status.changes.iter().any(|c| c.path == rel && c.untracked));
                        self.scm_confirm_discard(rel, untracked);
                    }
                    GitOpenChanges => {
                        let (staged_only, untracked) = self
                            .git
                            .as_ref()
                            .and_then(|g| g.status.changes.iter().find(|c| c.path == rel))
                            .map_or((false, false), |c| (c.is_staged() && c.worktree.is_none(), c.untracked));
                        self.git_open_diff(rel, staged_only, untracked);
                    }
                    GitFileHistory => {
                        self.history.clear();
                        self.open_overlay(OverlayKind::GitHistory, "");
                        self.git_request_history(Some(rel));
                    }
                    _ => {
                        let line = self.active_view().zip(self.active_doc()).map_or(1, |(v, d)| d.buffer.offset_to_point(v.selections.primary().head).0 + 1);
                        self.git_background(move |root| git::blame_line(root, &rel, line), GitMsg::Blame);
                    }
                }
            }
            GitCommit => self.git_commit(false),
            GitCommitAll => self.git_commit(true),
            GitGenerateMessage => self.git_generate_message(),
            GitCheckout => {
                self.branches.clear();
                self.open_overlay(OverlayKind::GitCheckout, "");
                self.git_request_branches();
            }
            GitRebase => {
                self.branches.clear();
                self.open_overlay(OverlayKind::GitRebase, "");
                self.git_request_branches();
            }
            GitMerge => {
                self.branches.clear();
                self.open_overlay(OverlayKind::GitMerge, "");
                self.git_request_branches();
            }
            GitInteractiveRebase => {
                self.history.clear();
                self.history_path = None;
                self.open_overlay(OverlayKind::GitRebaseFrom, "");
                self.git_request_history(None);
            }
            GitCherryPick => {
                self.pick_commits.clear();
                self.open_overlay(OverlayKind::GitCherryPick, "");
                self.git_background(|root| git::log_all(root, 300), GitMsg::PickCommits);
            }
            GitRevert => {
                self.history.clear();
                self.history_path = None;
                self.open_overlay(OverlayKind::GitRevert, "");
                self.git_request_history(None);
            }
            GitCherryPickContinue => self.git_job("cherry-pick", git::cherry_pick_continue),
            GitCherryPickSkip => self.git_job("cherry-pick", git::cherry_pick_skip),
            GitCherryPickAbort => self.git_job("cherry-pick", git::cherry_pick_abort),
            GitRevertContinue => self.git_job("revert", git::revert_continue),
            GitRevertSkip => self.git_job("revert", git::revert_skip),
            GitRevertAbort => self.git_job("revert", git::revert_abort),
            GitSubmodules => {
                self.submodules.clear();
                self.open_overlay(OverlayKind::GitSubmodules, "");
                self.git_background(git::submodules, GitMsg::Submodules);
            }
            GitSubmoduleUpdate => self.git_job("submodules", git::submodule_update),
            GitWorktrees => {
                self.worktrees.clear();
                self.open_overlay(OverlayKind::GitWorktrees, "");
                self.git_background(git::worktrees, GitMsg::Worktrees);
            }
            GitWorktreeAdd => {
                self.branches.clear();
                self.open_overlay(OverlayKind::GitWorktreeAdd, "");
                self.git_request_branches();
            }
            GitWorktreeRemove => {
                self.worktrees.clear();
                self.open_overlay(OverlayKind::GitWorktreeRemove, "");
                self.git_background(git::worktrees, GitMsg::Worktrees);
            }
            ShowGitGraph => self.open_graph_panel(),
            ShowGitTimeline => self.open_timeline_panel(),
            GitRebaseContinue => self.git_job("rebase", git::rebase_continue),
            GitRebaseSkip => self.git_job("rebase", git::rebase_skip),
            GitRebaseAbort => self.git_job("rebase-abort", git::rebase_abort),
            GitMergeContinue => self.git_job("merge", git::merge_continue),
            GitMergeAbort => self.git_job("merge-abort", git::merge_abort),
            GitCancel => self.git_cancel(),
            GitResolveConflicts => match self.active_rel() {
                Some(rel) => self.open_conflict_page(rel),
                None => self.set_status("The current editor is not a file in this repository"),
            },
            GitCreateBranch => self.open_overlay(OverlayKind::GitCreateBranch, ""),
            GitPull => self.git_job("pull", git::pull),
            GitPullFrom => {
                self.branches.clear();
                self.open_overlay(OverlayKind::GitPullFrom, "");
                self.git_request_branches();
            }
            GitPush => {
                let (publish, branch, ahead) = self.git.as_ref().map_or((false, String::new(), 0), |g| (g.status.upstream.is_none(), g.status.branch.clone().unwrap_or_default(), g.status.ahead));
                if publish {
                    self.git_job("publish", move |r| git::push(r).map(|_| format!("Published branch {branch} to the remote")));
                } else {
                    self.git_job("push", move |r| git::push(r).map(|_| format!("Pushed {ahead} commit{}", if ahead == 1 { "" } else { "s" })));
                }
            }
            GitSync => self.git_job("sync", git::sync),
            GitFetch => self.git_job("fetch", git::fetch),
            GitStash => self.git_job("stash", git::stash),
            GitStashPop => self.git_job("stash-pop", git::stash_pop),
            GitLog => {
                self.history.clear();
                self.open_overlay(OverlayKind::GitHistory, "");
                self.git_request_history(None);
            }
            _ => {}
        }
        cx.notify();
    }
}
