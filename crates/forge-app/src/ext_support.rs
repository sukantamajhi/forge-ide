//! Extensions in the app: install from Open VSX or a `.vsix`, list and remove them, and
//! use the color themes they contribute.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use forge_core::ext_lang::{parse_language_configuration, ExtLanguage};
use forge_core::icon_theme::IconTheme;
use forge_core::product_icons::ProductIcons;
use forge_core::settings::{config_dir, BUILTIN_ICON_THEME, BUILTIN_PRODUCT_ICON_THEME};
use forge_core::theme::{Theme, THEME_NAMES};
use forge_core::vscode_theme;
use forge_ext_host::openvsx::{self, Listing};
use forge_ext_host::{self as ext, Extension};
use forge_syntax::{Language, TextMateRegistry};

use crate::workspace::{Item, ItemAction, Workspace};

/// What a background extension job reports back.
pub(crate) enum ExtEvent {
    Found(Found),
    /// `Ok` carries the message to show.
    Installed(Result<String, String>),
}

/// Where downloaded extension icons are kept between runs.
pub fn icons_dir() -> PathBuf {
    config_dir().join("cache").join("ext-icons")
}

/// An installed extension's own icon (the `icon` of its manifest), if it is an image file inside its folder.
fn local_icon(e: &Extension) -> Option<PathBuf> {
    let rel = e.manifest_json.get("icon")?.as_str()?;
    let path = e.root.join(rel);
    let kind = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(kind.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg") {
        return None;
    }
    // An `icon` of "../../x" must not reach outside the extension.
    let inside = path.canonicalize().ok()?.starts_with(e.root.canonicalize().ok()?);
    (inside && path.is_file()).then_some(path)
}

pub fn extensions_dir() -> PathBuf {
    config_dir().join("extensions")
}

pub fn load_extensions() -> Vec<Extension> {
    ext::discover(&extensions_dir()).map(|(found, _)| found).unwrap_or_default()
}

/// A built-in theme, or one contributed by an installed extension. Unknown names give the default.
pub fn resolve_theme(extensions: &[Extension], name: &str) -> Theme {
    if !THEME_NAMES.contains(&name) {
        for extension in extensions {
            for theme in &extension.manifest.contributes.themes {
                if extension.localize(&theme.label) != name {
                    continue;
                }
                let Some(path) = extension.resolve(&theme.path) else { continue };
                if let Ok(loaded) = vscode_theme::load_theme_file(&path, name, theme.ui_theme.as_deref()) {
                    return loaded;
                }
            }
        }
    }
    Theme::by_name(name)
}

/// The icon theme called `name` from an installed extension. `None` (Bracer's own badges) for the
/// built-in name, an unknown name, or a theme that cannot be read.
pub fn resolve_icon_theme(extensions: &[Extension], name: &str) -> Option<IconTheme> {
    if name == BUILTIN_ICON_THEME {
        return None;
    }
    for extension in extensions {
        for theme in &extension.manifest.contributes.icon_themes {
            if extension.localize(&theme.label) != name && theme.id != name {
                continue;
            }
            let Some(path) = extension.resolve(&theme.path) else { continue };
            if let Ok(loaded) = IconTheme::load(&path, name, &extension.root) {
                return Some(loaded);
            }
        }
    }
    None
}

/// The product icon theme called `name` from an installed extension. `Ok(None)` is the built-in
/// Codicons (also for an unknown name); `Err` says why a theme could not be read.
pub fn resolve_product_icons(extensions: &[Extension], name: &str) -> Result<Option<ProductIcons>, String> {
    if name == BUILTIN_PRODUCT_ICON_THEME {
        return Ok(None);
    }
    for extension in extensions {
        for theme in &extension.manifest.contributes.product_icon_themes {
            if extension.localize(&theme.label) != name && theme.id != name {
                continue;
            }
            let Some(path) = extension.resolve(&theme.path) else { continue };
            return ProductIcons::load(&path, name, &extension.root).map(Some).map_err(|e| format!("{name}: {e}"));
        }
    }
    Ok(None)
}

/// Read the languages and TextMate grammars the installed extensions contribute. Languages
/// Bracer bundles keep their tree-sitter grammar. The strings say what could not be used.
pub fn build_ext_languages(extensions: &[Extension]) -> (Vec<ExtLanguage>, TextMateRegistry, Vec<String>) {
    let registry = TextMateRegistry::new();
    let mut warnings = Vec::new();
    // Which registered grammar colors each language id.
    let mut grammar_of: HashMap<String, String> = HashMap::new();
    for extension in extensions {
        for grammar in &extension.manifest.contributes.grammars {
            if grammar.scope_name.is_empty() {
                continue;
            }
            let Some(path) = extension.resolve(&grammar.path) else {
                warnings.push(format!("{}: grammar path {:?} leaves the extension folder", extension.id(), grammar.path));
                continue;
            };
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
                warnings.push(format!("{}: grammar {} is not JSON (plist and YAML grammars are not read yet)", extension.id(), grammar.path));
                continue;
            }
            match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| registry.add_grammar(&grammar.scope_name, &bytes)) {
                Ok(()) => {
                    if let Some(language) = &grammar.language {
                        grammar_of.entry(language.clone()).or_insert_with(|| grammar.scope_name.clone());
                    }
                }
                Err(error) => warnings.push(format!("{}: grammar {}: {error}", extension.id(), grammar.path)),
            }
        }
    }
    let mut languages = Vec::new();
    for extension in extensions {
        for language in &extension.manifest.contributes.languages {
            if language.id.is_empty() || Language::from_name(&language.id).is_some() {
                continue;
            }
            let config = language
                .configuration
                .as_deref()
                .and_then(|c| extension.resolve(c))
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|text| parse_language_configuration(&text).ok())
                .unwrap_or_default();
            languages.push(ExtLanguage {
                id: language.id.clone(),
                name: language.aliases.first().cloned().unwrap_or_else(|| language.id.clone()),
                extensions: language.extensions.clone(),
                filenames: language.filenames.clone(),
                patterns: language.filename_patterns.clone(),
                config,
                grammar: grammar_of.get(&language.id).cloned(),
            });
        }
    }
    (languages, registry, warnings)
}

fn short(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}...", flat.chars().take(max).collect::<String>().trim_end())
    }
}

impl Workspace {
    /// Give `doc` an extension's language when Bracer has no built-in one for its file name.
    pub fn attach_ext_language(&self, doc: &mut crate::workspace::Doc) {
        if doc.language.is_some() || doc.readonly {
            return;
        }
        let name = doc.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(language) = forge_core::ext_lang::detect(&self.ext_langs, &name) {
            doc.use_ext_language(language, &self.tm);
        }
    }

    /// Reload the languages of the installed extensions and re-detect open files.
    pub fn refresh_ext_languages(&mut self) {
        let (languages, registry, _) = build_ext_languages(&self.extensions);
        self.ext_langs = languages;
        self.tm = registry;
        for ix in 0..self.docs.len() {
            let mut doc = std::mem::replace(&mut self.docs[ix], crate::workspace::Doc::new_virtual(PathBuf::new(), "", "", false));
            doc.ext_lang = None;
            doc.tm = None;
            self.attach_ext_language(&mut doc);
            self.docs[ix] = doc;
        }
    }

    /// Built-in themes followed by those of installed extensions.
    pub fn theme_items(&self, query: &str) -> Vec<Item> {
        let query = query.to_lowercase();
        let wanted = |name: &str| query.is_empty() || name.to_lowercase().contains(&query);
        let mut items = Vec::new();
        let mut add = |name: String, source: String| {
            let detail = if name == self.theme.name { "current".to_owned() } else { source };
            items.push(Item { label: name.clone(), detail, positions: Vec::new(), action: ItemAction::Theme(name) });
        };
        for name in THEME_NAMES.iter().filter(|n| wanted(n)) {
            add((*name).to_owned(), String::new());
        }
        for extension in &self.extensions {
            for theme in &extension.manifest.contributes.themes {
                let label = extension.localize(&theme.label);
                if wanted(&label) {
                    add(label, extension.display_name());
                }
            }
        }
        items
    }

    /// Bracer's badges followed by the icon themes of installed extensions.
    pub fn icon_theme_items(&self, query: &str) -> Vec<Item> {
        let query = query.to_lowercase();
        let mut items = Vec::new();
        let current = &self.settings.icon_theme;
        let mut add = |name: String, source: String| {
            if query.is_empty() || name.to_lowercase().contains(&query) {
                let detail = if &name == current { "current".to_owned() } else { source };
                items.push(Item { label: name.clone(), detail, positions: Vec::new(), action: ItemAction::IconTheme(name) });
            }
        };
        add(BUILTIN_ICON_THEME.to_owned(), "letter badges".to_owned());
        for extension in &self.extensions {
            for theme in &extension.manifest.contributes.icon_themes {
                add(extension.localize(&theme.label), extension.display_name());
            }
        }
        items
    }

    /// The built-in Codicons followed by the product icon themes of installed extensions.
    pub fn product_icon_theme_items(&self, query: &str) -> Vec<Item> {
        let query = query.to_lowercase();
        let mut items = Vec::new();
        let current = &self.settings.product_icon_theme;
        let mut add = |name: String, source: String| {
            if query.is_empty() || name.to_lowercase().contains(&query) {
                let detail = if &name == current { "current".to_owned() } else { source };
                items.push(Item { label: name.clone(), detail, positions: Vec::new(), action: ItemAction::ProductIconTheme(name) });
            }
        };
        add(BUILTIN_PRODUCT_ICON_THEME.to_owned(), "Codicons".to_owned());
        for extension in &self.extensions {
            for theme in &extension.manifest.contributes.product_icon_themes {
                add(extension.localize(&theme.label), extension.display_name());
            }
        }
        items
    }

    pub fn ext_result_items(&self, query: &str) -> Vec<Item> {
        let query = query.to_lowercase();
        self.ext_listings
            .iter()
            .enumerate()
            .filter(|(_, l)| query.is_empty() || l.display_name.to_lowercase().contains(&query) || l.id().to_lowercase().contains(&query))
            .map(|(i, l)| Item {
                label: format!("{}  ({})", l.display_name, l.id()),
                detail: format!("v{} - {}", l.version, short(&l.description, 48)),
                positions: Vec::new(),
                action: ItemAction::ExtListing(i),
            })
            .collect()
    }

    pub fn ext_installed_items(&self, query: &str) -> Vec<Item> {
        let query = query.to_lowercase();
        self.extensions
            .iter()
            .enumerate()
            .filter(|(_, e)| query.is_empty() || e.display_name().to_lowercase().contains(&query) || e.id().to_lowercase().contains(&query))
            .map(|(i, e)| Item {
                label: format!("{} {}", e.display_name(), e.manifest.version),
                detail: format!("{} - Enter uninstalls", e.supported_summary()),
                positions: Vec::new(),
                action: ItemAction::ExtInstalled(i),
            })
            .collect()
    }

    /// Search Open VSX on a background thread. A `publisher.name` that matches nothing is looked up directly.
    pub fn start_ext_search(&mut self, query: String) {
        if self.ext_rx.is_some() {
            self.warn("An extension job is already running");
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(ExtEvent::Found(find_listings(&query)));
        });
        self.ext_rx = Some(rx);
        self.set_status("Searching Open VSX...");
    }

    /// Open the Extensions view; the first time, list what Open VSX offers.
    pub fn open_extensions_view(&mut self) {
        self.sidebar_view = crate::workspace::SidebarView::Extensions;
        self.focus = crate::workspace::Focus::Extensions;
        // Again after a failure: the network may be back.
        if (!self.ext_panel.searched || self.ext_panel.error.is_some()) && !self.ext_panel.waiting {
            self.start_panel_search();
        }
    }

    /// Search Open VSX for what is typed in the Extensions view (nothing typed lists popular ones).
    /// It does not wait for an install, and a newer search takes the place of one that is running.
    pub fn start_panel_search(&mut self) {
        let query = self.ext_panel.query.text().trim().to_owned();
        self.ext_panel.waiting = true;
        self.ext_panel.error = None;
        self.ext_panel.shown_query = query.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(find_listings(&query));
        });
        self.ext_panel.rx = Some(rx);
    }

    fn poll_panel_search(&mut self) -> bool {
        let Some(found) = self.ext_panel.rx.as_ref().map(Receiver::try_recv) else { return false };
        let found = match found {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("the search stopped unexpectedly".to_owned()),
        };
        self.ext_panel.rx = None;
        self.ext_panel.waiting = false;
        self.ext_panel.searched = true;
        self.ext_scroll.set_offset(Default::default());
        // An icon that could not be fetched before gets another chance.
        for id in self.ext_icon_loads.failed.drain(..) {
            self.ext_icon_asked.remove(&id);
        }
        match found {
            Ok(listings) => self.ext_panel.results = listings,
            Err(error) => {
                self.ext_panel.results.clear();
                self.ext_panel.error = Some(error);
            }
        }
        true
    }

    pub fn start_ext_install(&mut self, listing: Listing) {
        if self.ext_rx.is_some() {
            self.warn("An extension job is already running");
            return;
        }
        self.ext_installing = Some(listing.id());
        let (tx, rx) = mpsc::channel();
        let label = listing.id();
        let file_name = format!("forge-{}-{}.vsix", std::process::id(), label.replace(['/', '\\', ':'], "_"));
        std::thread::spawn(move || {
            let file = std::env::temp_dir().join(file_name);
            let result = openvsx::download(&listing, &file).and_then(|()| install_file(&file));
            let _ = std::fs::remove_file(&file);
            let _ = tx.send(ExtEvent::Installed(result));
        });
        self.ext_rx = Some(rx);
        self.set_status(format!("Installing {label} from Open VSX..."));
    }

    pub fn start_vsix_install(&mut self, path: String) {
        if self.ext_rx.is_some() {
            self.warn("An extension job is already running");
            return;
        }
        let file = PathBuf::from(path.trim().trim_matches('"'));
        if !file.is_file() {
            self.set_status(format!("{} is not a file", file.display()));
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(ExtEvent::Installed(install_file(&file)));
        });
        self.ext_rx = Some(rx);
        self.set_status("Installing extension...");
    }

    /// Find icons for what the Extensions view shows, and pick up the ones that have been downloaded.
    /// Installed extensions use the icon file they came with; Open VSX results get theirs from open-vsx.org,
    /// once, several at a time in the background, and keep it in the cache folder.
    pub fn poll_ext_icons(&mut self) -> bool {
        let mut changed = false;
        for e in &self.extensions {
            let id = e.id();
            if self.ext_icons.contains_key(&id) || !self.ext_icon_asked.insert(format!("local:{id}")) {
                continue;
            }
            if let Some(path) = local_icon(e) {
                self.ext_icons.insert(id, path);
                changed = true;
            }
        }
        let wanted: Vec<(String, String, PathBuf)> = self
            .ext_panel
            .results
            .iter()
            .filter(|l| !self.ext_icons.contains_key(&l.id()) && !self.ext_icon_asked.contains(&l.id()))
            .filter_map(|l| Some((l.id(), l.icon_url.clone()?, icons_dir().join(l.icon_file_name()?))))
            .collect();
        let (mut ids, mut jobs) = (Vec::new(), Vec::new());
        for (id, url, dest) in wanted {
            self.ext_icon_asked.insert(id.clone());
            if dest.is_file() {
                self.ext_icons.insert(id, dest);
                changed = true;
                continue;
            }
            ids.push(id);
            jobs.push(openvsx::IconJob { url, file: dest });
        }
        if !jobs.is_empty() {
            self.ext_icon_loads.start(ids, jobs);
        }
        while let Ok((id, path)) = self.ext_icon_loads.done.try_recv() {
            match path {
                Some(path) => {
                    self.ext_icons.insert(id, path);
                    changed = true;
                }
                None => self.ext_icon_loads.failed.push(id),
            }
        }
        changed
    }

    /// Pick up a finished search or install.
    pub fn poll_ext(&mut self) -> bool {
        let found = self.poll_panel_search();
        let Some(rx) = &self.ext_rx else { return found };
        let event = match rx.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return found,
            Err(TryRecvError::Disconnected) => ExtEvent::Installed(Err("the extension job stopped unexpectedly".to_owned())),
        };
        self.ext_rx = None;
        self.ext_installing = None;
        match event {
            ExtEvent::Found(Ok(listings)) if listings.is_empty() => self.set_status("No extensions found on Open VSX"),
            ExtEvent::Found(Ok(listings)) => {
                self.ext_listings = listings;
                self.set_status("Choose an extension to install");
                self.open_overlay(crate::workspace::OverlayKind::ExtResults, "");
            }
            ExtEvent::Found(Err(error)) => self.fail(format!("Open VSX search failed: {error}")),
            ExtEvent::Installed(Ok(message)) => {
                self.extensions = load_extensions();
                self.refresh_ext_languages();
                self.snippets = crate::snippet_support::load_snippets(&self.extensions, self.settings.builtin_snippets);
                self.theme = resolve_theme(&self.extensions, &self.settings.theme);
                self.icon_theme = resolve_icon_theme(&self.extensions, &self.settings.icon_theme);
                self.product_dirty = true;
                self.restart_host();
                self.set_status(message);
            }
            ExtEvent::Installed(Err(error)) => self.fail(format!("Extension install failed: {error}")),
        }
        true
    }

    pub fn perform_ext_item(&mut self, action: ItemAction) {
        match action {
            ItemAction::ExtListing(i) => {
                if let Some(listing) = self.ext_listings.get(i).cloned() {
                    self.start_ext_install(listing);
                }
            }
            ItemAction::ExtInstalled(i) => {
                let Some(extension) = self.extensions.get(i) else { return };
                let id = extension.id();
                match ext::uninstall(&extensions_dir(), &id) {
                    Ok(_) => {
                        self.extensions = load_extensions();
                        self.refresh_ext_languages();
                        self.snippets = crate::snippet_support::load_snippets(&self.extensions, self.settings.builtin_snippets);
                        self.theme = resolve_theme(&self.extensions, &self.settings.theme);
                        self.icon_theme = resolve_icon_theme(&self.extensions, &self.settings.icon_theme);
                self.product_dirty = true;
                        self.restart_host();
                        self.set_status(format!("Uninstalled {id}"));
                    }
                    Err(error) => self.fail(format!("Could not uninstall {id}: {error:#}")),
                }
            }
            _ => {}
        }
    }
}

pub(crate) type Found = Result<Vec<Listing>, String>;

/// Search Open VSX. An exact `publisher.name` goes first, whether or not the search ranked it. Blocks.
fn find_listings(query: &str) -> Found {
    std::thread::scope(|scope| {
        let exact = (query.contains('.') && !query.contains(' ')).then(|| scope.spawn(|| openvsx::lookup(query)));
        let found = openvsx::search(query, 30);
        match exact.and_then(|job| job.join().ok()) {
            Some(Ok(exact)) => {
                let mut list = found.unwrap_or_default();
                list.retain(|l| l.id() != exact.id());
                list.insert(0, exact);
                Ok(list)
            }
            _ => found,
        }
    })
}

/// Icon downloads running in the background, and what came back.
pub(crate) struct IconLoads {
    tell: mpsc::Sender<(String, Option<PathBuf>)>,
    pub done: Receiver<(String, Option<PathBuf>)>,
    /// Extensions whose icon could not be fetched.
    pub failed: Vec<String>,
}

impl Default for IconLoads {
    fn default() -> Self {
        let (tell, done) = mpsc::channel();
        Self { tell, done, failed: Vec::new() }
    }
}

impl IconLoads {
    /// Fetch the icons of the extensions `ids`, in order. Those of an earlier list carry on beside them.
    fn start(&self, ids: Vec<String>, jobs: Vec<openvsx::IconJob>) {
        let tell = self.tell.clone();
        std::thread::spawn(move || {
            openvsx::fetch_icons(&jobs, |i, ok| {
                let _ = tell.send((ids[i].clone(), ok.then(|| jobs[i].file.clone())));
            });
        });
    }
}

/// Install a `.vsix` and describe what came of it.
fn install_file(file: &std::path::Path) -> Result<String, String> {
    let installed = ext::vsix::install_vsix(file, &extensions_dir()).map_err(|e| format!("{e:#}"))?;
    let themes = installed.manifest.contributes.themes.len();
    let icon_themes = installed.manifest.contributes.icon_themes.len();
    let hint = if themes > 0 {
        " Use \"Preferences: Color Theme\" to pick one."
    } else if icon_themes > 0 {
        " Use \"File Icon Theme\" to pick one."
    } else {
        ""
    };
    Ok(format!("Installed {} {} ({}).{hint}", installed.id(), installed.manifest.version, installed.supported_summary()))
}
