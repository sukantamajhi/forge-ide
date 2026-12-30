//! The views an extension adds to the window: their containers (an icon in the side bar), the views in them, what is said
//! in an empty one, and the menus and icons of its commands. All of it is declared in `package.json`; what a view shows
//! comes from the running extension.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::Value;

use crate::Extension;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    /// The name of a Codicon.
    Codicon(String),
    Files { light: PathBuf, dark: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub title: String,
    pub icon: Option<Icon>,
    pub when: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub id: String,
    pub name: String,
    pub container: String,
    pub when: String,
    /// Closed (or hidden) until the user opens it.
    pub closed: bool,
}

/// What an empty view says: text with `[Label](command:id)` lines that are buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcome {
    pub view: String,
    pub contents: String,
    pub when: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    pub run: Run,
    pub when: String,
    /// `inline` and `navigation` are buttons; the others are parts of a menu, in the order of their names.
    pub group: String,
    pub order: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Run {
    Command(String),
    Submenu(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    pub title: String,
    pub category: String,
    pub icon: Option<Icon>,
    /// When it can be chosen, where it is shown.
    pub enabled: String,
}

/// What the installed extensions add, all together.
#[derive(Clone, Debug, Default)]
pub struct Contributed {
    pub containers: Vec<Container>,
    pub views: Vec<View>,
    pub welcome: Vec<Welcome>,
    pub menus: HashMap<String, Vec<MenuEntry>>,
    pub commands: HashMap<String, CommandInfo>,
}

/// Containers that belong to the editor itself. Those Bracer shows elsewhere (or not at all) get a side bar view of their own.
const BUILT_IN: [(&str, &str, &str); 4] = [("debug", "Run and Debug", "debug-alt"), ("test", "Testing", "beaker"), ("remote", "Remote Explorer", "remote-explorer"), ("panel", "Views", "layout-panel")];

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn list_of<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    // One entry may stand alone.
    match value.get(key) {
        Some(Value::Array(items)) => items.as_slice(),
        Some(one @ Value::Object(_)) => std::slice::from_ref(one),
        _ => &[],
    }
    .iter()
}

/// The parts of an object that maps a name to a list.
fn lists_of<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = (&'a String, &'a Vec<Value>)> {
    value.get(key).and_then(Value::as_object).into_iter().flatten().filter_map(|(name, list)| Some((name, list.as_array()?)))
}

/// `$(name)` as the name of a Codicon.
pub fn codicon_name(text: &str) -> Option<&str> {
    text.strip_prefix("$(")?.strip_suffix(')')
}

impl Extension {
    fn icon(&self, value: Option<&Value>) -> Option<Icon> {
        match value? {
            Value::String(text) => match codicon_name(text) {
                Some(name) => Some(Icon::Codicon(name.to_owned())),
                None => self.resolve(text).map(|path| Icon::Files { light: path.clone(), dark: path }),
            },
            both => {
                let file = |key| self.resolve(both.get(key)?.as_str()?);
                let (light, dark) = (file("light"), file("dark"));
                let light = light.or_else(|| dark.clone())?;
                Some(Icon::Files { dark: dark.unwrap_or_else(|| light.clone()), light })
            }
        }
    }

    /// Add what this extension declares to `all`.
    fn contribute(&self, all: &mut Contributed) {
        let Some(contributes) = self.manifest_json.get("contributes") else { return };
        let title = |value: &Value, key: &str| self.localize(str_of(value, key));
        for (_, containers) in lists_of(contributes, "viewsContainers") {
            for c in containers.iter().filter(|c| !str_of(c, "id").is_empty()) {
                if !all.containers.iter().any(|known| known.id == str_of(c, "id")) {
                    all.containers.push(Container { id: str_of(c, "id").to_owned(), title: title(c, "title"), icon: self.icon(c.get("icon")), when: str_of(c, "when").to_owned() });
                }
            }
        }
        for (container, views) in lists_of(contributes, "views") {
            // A web page in the side bar is not something Bracer can show, so it does not pretend to.
            for v in views.iter().filter(|v| !str_of(v, "id").is_empty() && str_of(v, "type") != "webview") {
                if all.views.iter().any(|known| known.id == str_of(v, "id")) {
                    continue;
                }
                all.views.push(View {
                    id: str_of(v, "id").to_owned(),
                    name: title(v, "name"),
                    container: container.clone(),
                    when: str_of(v, "when").to_owned(),
                    closed: matches!(str_of(v, "visibility"), "collapsed" | "hidden"),
                });
            }
        }
        for w in list_of(contributes, "viewsWelcome") {
            all.welcome.push(Welcome { view: str_of(w, "view").to_owned(), contents: title(w, "contents"), when: str_of(w, "when").to_owned() });
        }
        for (menu, entries) in lists_of(contributes, "menus") {
            let list = all.menus.entry(menu.clone()).or_default();
            for e in entries {
                let run = match (str_of(e, "command"), str_of(e, "submenu")) {
                    ("", "") => continue,
                    ("", submenu) => Run::Submenu(submenu.to_owned()),
                    (command, _) => Run::Command(command.to_owned()),
                };
                let (group, order) = str_of(e, "group").split_once('@').unwrap_or((str_of(e, "group"), "0"));
                list.push(MenuEntry { run, when: str_of(e, "when").to_owned(), group: group.to_owned(), order: order.parse().unwrap_or(0) });
            }
        }
        for c in list_of(contributes, "commands") {
            let info = CommandInfo { title: title(c, "title"), category: title(c, "category"), icon: self.icon(c.get("icon")), enabled: str_of(c, "enablement").to_owned() };
            all.commands.insert(str_of(c, "command").to_owned(), info);
        }
    }
}

impl Contributed {
    /// What `extensions` add. Only those with code count: a view without any would stay empty.
    pub fn gather<'a>(extensions: impl IntoIterator<Item = &'a Extension>) -> Self {
        let mut all = Self::default();
        for extension in extensions.into_iter().filter(|e| e.needs_node_host()) {
            extension.contribute(&mut all);
        }
        for (id, title, icon) in BUILT_IN {
            if all.views.iter().any(|v| v.container == id) && !all.containers.iter().any(|c| c.id == id) {
                all.containers.push(Container { id: id.to_owned(), title: title.to_owned(), icon: Some(Icon::Codicon(icon.to_owned())), when: String::new() });
            }
        }
        // One without a view Bracer can show would only be an icon that opens nothing.
        let views = &all.views;
        all.containers.retain(|c| views.iter().any(|v| v.container == c.id));
        all
    }

    pub fn view(&self, id: &str) -> Option<&View> {
        self.views.iter().find(|v| v.id == id)
    }

    /// The entries of a menu that hold now, sorted: `navigation` first, then the groups by name. Submenus are opened out in place.
    pub fn menu<'a>(&'a self, menu: &'a str, holds: &dyn Fn(&str) -> bool) -> Vec<(String, String)> {
        let mut found = Vec::new();
        self.collect(menu, holds, &mut vec![menu], &mut found);
        found
    }

    fn collect<'a>(&'a self, menu: &str, holds: &dyn Fn(&str) -> bool, opened: &mut Vec<&'a str>, into: &mut Vec<(String, String)>) {
        let mut entries: Vec<&MenuEntry> = self.menus.get(menu).into_iter().flatten().filter(|e| holds(&e.when)).collect();
        // Entries without a group come last.
        entries.sort_by_key(|e| (e.group != "navigation", e.group.is_empty(), e.group.clone(), e.order));
        for e in entries {
            match &e.run {
                Run::Command(id) => into.push((e.group.clone(), id.clone())),
                // A submenu may name itself.
                Run::Submenu(id) if !opened.contains(&id.as_str()) => {
                    let from = into.len();
                    opened.push(id);
                    self.collect(id, holds, opened, into);
                    opened.pop();
                    for (group, _) in &mut into[from..] {
                        *group = format!("{}/{group}", e.group);
                    }
                }
                Run::Submenu(_) => {}
            }
        }
    }

    /// Whether the palette lists `command`. An extension leaves out those that only make sense in its views.
    pub fn in_palette(&self, command: &str, holds: &dyn Fn(&str) -> bool) -> bool {
        let mut said = self.menus.get("commandPalette").into_iter().flatten().filter(|e| e.run == Run::Command(command.to_owned())).peekable();
        said.peek().is_none() || said.any(|e| holds(&e.when))
    }
}

/// A line of what an empty view says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WelcomeLine {
    Text(String),
    Button { label: String, command: String },
}

/// Split the text of an empty view into words and buttons. A link in the middle of a line keeps only its words.
pub fn welcome_lines(contents: &str) -> Vec<WelcomeLine> {
    let link = regex::Regex::new(r#"\[([^\]]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)"#).expect("a valid pattern");
    contents
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|line| match link.captures(line) {
            Some(c) if c[0].len() == line.len() && c[2].starts_with("command:") => {
                // Arguments follow a `?`, which Bracer does not pass on.
                WelcomeLine::Button { label: c[1].to_owned(), command: c[2]["command:".len()..].split('?').next().unwrap_or_default().to_owned() }
            }
            _ => WelcomeLine::Text(link.replace_all(line, "$1").replace("**", "").replace('`', "")),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extension(contributes: Value) -> Extension {
        let json = serde_json::json!({ "name": "a", "main": "m.js", "contributes": contributes });
        let mut e = Extension::new(PathBuf::from("C:/exts/a"), crate::parse_manifest(&json.to_string()).unwrap());
        e.nls.insert("title".into(), "Tasks".into());
        e.manifest_json = json;
        e
    }

    fn sample() -> Contributed {
        Contributed::gather(&[extension(serde_json::json!({
            "viewsContainers": { "activitybar": [{ "id": "box", "title": "%title%", "icon": "media/box.svg", "when": "on" }, { "id": "empty", "title": "E", "icon": "$(x)" }], "panel": 3 },
            "views": {
                "box": [{ "id": "box.tree", "name": "%title%" }, { "id": "box.page", "name": "Page", "type": "webview" }],
                "explorer": [{ "id": "box.more", "name": "More", "when": "on", "visibility": "collapsed" }, { "name": "no id" }],
                "debug": [{ "id": "box.debug", "name": "D" }]
            },
            "viewsWelcome": { "view": "box.tree", "contents": "Nothing yet.\n[Add One](command:box.add)", "when": "!on" },
            "submenus": [{ "id": "box.sub", "label": "Sub" }],
            "menus": {
                "view/title": [{ "command": "box.z", "group": "2_last" }, { "command": "box.b", "group": "navigation@2" }, { "command": "box.a", "group": "navigation@1", "when": "view == box.tree" }, { "command": "box.off", "when": "off" }, { "bad": 1 }],
                "view/item/context": [{ "submenu": "box.sub", "group": "1_x" }, { "command": "box.end" }],
                "box.sub": [{ "command": "box.in", "group": "g" }, { "submenu": "box.sub" }],
                "commandPalette": [{ "command": "box.a", "when": "false" }]
            },
            "commands": [{ "command": "box.a", "title": "%title%", "category": "Box", "icon": { "light": "l.svg", "dark": "d.svg" } }, { "command": "box.b", "title": "B", "icon": "$(add)", "enablement": "on" }]
        }))])
    }

    #[test]
    fn views_and_their_containers_are_read() {
        let all = sample();
        let containers: Vec<&str> = all.containers.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(containers, ["box", "debug"], "one without a view it can show is left out; one of the editor's own is added");
        assert_eq!((all.containers[0].title.as_str(), all.containers[0].when.as_str()), ("Tasks", "on"));
        assert!(matches!(&all.containers[0].icon, Some(Icon::Files { dark, .. }) if dark.ends_with("media/box.svg")));
        let mut views: Vec<(&str, &str, bool)> = all.views.iter().map(|v| (v.id.as_str(), v.container.as_str(), v.closed)).collect();
        views.sort();
        assert_eq!(views, [("box.debug", "debug", false), ("box.more", "explorer", true), ("box.tree", "box", false)]);
        assert_eq!(all.view("box.more").unwrap().when, "on");
        assert_eq!(all.commands["box.b"].icon, Some(Icon::Codicon("add".into())));
        assert_eq!((all.commands["box.b"].enabled.as_str(), all.commands["box.a"].category.as_str()), ("on", "Box"));
        assert!(matches!(&all.commands["box.a"].icon, Some(Icon::Files { light, dark }) if light.ends_with("l.svg") && dark.ends_with("d.svg")));
    }

    #[test]
    fn menus_are_sorted_and_only_have_what_holds() {
        let all = sample();
        let holds = |clause: &str| crate::when::holds(clause, &|key| if key == "view" { "box.tree".into() } else { Value::Null });
        let ids = |menu: &str| all.menu(menu, &holds).into_iter().map(|(_, id)| id).collect::<Vec<_>>();
        assert_eq!(ids("view/title"), ["box.a", "box.b", "box.z"]);
        assert_eq!(ids("view/item/context"), ["box.in", "box.end"], "a submenu that names itself ends");
        assert!(ids("no/such/menu").is_empty());
        assert!(!all.in_palette("box.a", &holds) && all.in_palette("box.b", &holds));
    }

    #[test]
    fn an_empty_view_has_words_and_buttons() {
        let lines = welcome_lines("Open a [folder](https://x.y) **first**.\n\n[Open It](command:a.open?%5B1%5D)\n[Docs](https://x.y)\nor [run](command:a.b) it");
        let text = |t: &str| WelcomeLine::Text(t.to_owned());
        assert_eq!(lines, [text("Open a folder first."), WelcomeLine::Button { label: "Open It".into(), command: "a.open".into() }, text("Docs"), text("or run it")]);
    }

    #[test]
    fn nothing_is_read_from_what_cannot_run_or_makes_no_sense() {
        let mut theme = extension(serde_json::json!({ "views": { "explorer": [{ "id": "v", "name": "V" }] } }));
        theme.manifest.main = None;
        assert!(Contributed::gather(&[theme]).views.is_empty());
        let odd = extension(serde_json::json!({ "views": [1], "menus": "x", "viewsWelcome": 2, "viewsContainers": [] }));
        assert!(Contributed::gather(&[odd]).views.is_empty());
    }
}
