//! Tree views of a real extension under real Node, asked for the way the editor asks. Skipped when Node is not installed.

use std::path::Path;
use std::time::{Duration, Instant};

use forge_ext_host::host::{find_node, install_host_files, ActivationEvent, ExtHost, Incoming};
use forge_ext_host::load;
use serde_json::{json, Value};

struct Session {
    host: ExtHost,
    seen: Vec<Incoming>,
}

impl Session {
    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let rx = self.host.request(method, params);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.seen.extend(self.host.poll());
            if let Ok(result) = rx.try_recv() {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer to {method}; saw {:#?}", self.seen);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The next notification called `name`, dropping what came before it.
    fn next(&mut self, name: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.seen.extend(self.host.poll());
            if let Some(at) = self.seen.iter().position(|m| matches!(m, Incoming::Notification { method, .. } if method == name)) {
                let Incoming::Notification { params, .. } = self.seen.drain(..=at).next_back().unwrap() else { unreachable!() };
                return params;
            }
            assert!(Instant::now() < deadline, "no {name}; saw {:#?}", self.seen);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn children(&mut self, view: &str, item: Value) -> Vec<Value> {
        self.ask("tree.children", json!({ "view": view, "item": item })).unwrap().as_array().unwrap().clone()
    }
}

fn labels(items: &[Value]) -> Vec<&str> {
    items.iter().map(|i| i["label"].as_str().unwrap()).collect()
}

#[test]
fn an_extension_fills_its_trees_and_hears_what_happens_in_them() {
    let Some(node) = find_node() else {
        eprintln!("skipped: node is not installed");
        return;
    };
    let work = std::env::temp_dir().join(format!("forge-trees-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(work.join("project/sub")).unwrap();
    std::fs::write(work.join("project/a.txt"), "one\ntwo\n").unwrap();
    let script = install_host_files(&work.join("host")).unwrap();
    let extension = load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tree-view")).unwrap();
    assert!(extension.activates_on(&ActivationEvent::View("shelf.books".into())), "without listing it");
    assert!(!extension.activates_on(&ActivationEvent::View("other".into())) && !extension.activates_on(&ActivationEvent::Startup));

    let mut s = Session { host: ExtHost::start(&node, &script, &work).unwrap(), seen: Vec::new() };
    s.ask("init", json!({ "extensions": [extension.host_description()], "settings": { "shelf.sort.order": "down" }, "folders": [work.join("project").to_string_lossy()], "languages": [], "storageDir": work.join("storage").to_string_lossy() })).unwrap();
    s.ask("activate", json!({ "id": extension.id() })).unwrap();

    let registered = s.next("tree.registered");
    assert_eq!((registered["view"].as_str(), registered["showCollapseAll"].as_bool()), (Some("shelf.books"), Some(true)));
    let updated = s.next("tree.updated");
    assert_eq!(updated["badge"], json!({ "value": 3, "tooltip": "books" }));
    assert_eq!(s.next("tree.updated")["message"], "Tick what you have read.");
    assert_eq!(s.next("log")["text"], "sorted by title down {\"a\":1}");
    assert_eq!(s.next("context.set"), json!({ "key": "shelf.ready", "value": true }));

    // The tree, level by level.
    let roots = s.children("shelf.books", Value::Null);
    assert_eq!(labels(&roots), ["Le Guin", "Lem"]);
    assert_eq!((roots[0]["collapsible"].as_u64(), roots[1]["collapsible"].as_u64()), (Some(2), Some(1)));
    assert_eq!(roots[0]["icon"], json!({ "codicon": "account", "color": "charts.blue" }));
    let books = s.children("shelf.books", roots[0]["handle"].clone());
    assert_eq!(labels(&books), ["The Dispossessed", "Always Coming Home"]);
    let book = &books[0];
    assert_eq!((book["handle"].as_str(), book["context"].as_str(), book["description"].as_str()), (Some("#book-1974"), Some("book"), Some("1974")));
    assert_eq!((book["runs"].as_bool(), book["checkbox"].as_bool(), book["collapsible"].as_u64()), (Some(true), Some(false), Some(0)));
    assert_eq!(book["tooltip"], "**The Dispossessed** by Le Guin");
    assert!(s.children("shelf.books", json!("/no such")).is_empty());
    assert!(s.ask("tree.children", json!({ "view": "no.such" })).is_err());

    // Its own command, with the object the extension gave it.
    s.ask("tree.run", json!({ "view": "shelf.books", "item": "#book-1974" })).unwrap();
    assert_eq!(s.next("window.message")["text"], "The Dispossessed was written in 1974");

    // A command of the menu changes one element: only that one is told again, under the handle it has.
    s.ask("tree.action", json!({ "view": "shelf.books", "item": "#book-1974", "command": "shelf.rename" })).unwrap();
    let changed = s.next("tree.changed");
    assert_eq!((changed["items"][0]["handle"].as_str(), changed["items"][0]["label"].as_str()), (Some("#book-1974"), Some("THE DISPOSSESSED")));

    // Ticked, and still ticked when the tree is asked for again.
    s.host.notify("tree.checked", json!({ "view": "shelf.books", "item": "#book-1974", "checked": true }));
    assert_eq!(s.children("shelf.books", roots[0]["handle"].clone())[0]["checkbox"], true);

    // One removed: the whole tree is to be asked for again, and the handles of the others stay.
    s.ask("tree.action", json!({ "view": "shelf.books", "item": "#book-1985", "command": "shelf.remove" })).unwrap();
    assert_eq!(s.next("tree.changed")["all"], true);
    let again = s.children("shelf.books", Value::Null);
    assert_eq!(again[0]["handle"], roots[0]["handle"]);
    assert_eq!(labels(&s.children("shelf.books", again[0]["handle"].clone())), ["THE DISPOSSESSED"]);

    // Revealing one that was never shown gives the way down to it.
    s.ask("executeCommand", json!({ "command": "shelf.find" })).unwrap();
    assert_eq!(s.next("tree.reveal"), json!({ "view": "shelf.books", "path": [roots[1]["handle"], "#book-1961"], "select": true, "focus": true, "expand": false }));

    s.host.notify("tree.expanded", json!({ "view": "shelf.books", "item": roots[1]["handle"], "expanded": true }));
    let log = s.next("log");
    assert_eq!(log["text"], "expand Lem", "{log}");

    // An empty tree, then one with something in it.
    assert!(s.children("shelf.wishes", Value::Null).is_empty());
    s.ask("executeCommand", json!({ "command": "shelf.wish" })).unwrap();
    assert_eq!(s.next("tree.changed")["view"], "shelf.wishes");
    assert_eq!(labels(&s.children("shelf.wishes", Value::Null)), ["Wish 1"]);

    // Files take their name and icon from where they are, and open at a line.
    let files = s.children("shelf.files", Value::Null);
    assert_eq!(labels(&files), ["a.txt"]);
    assert_eq!(files[0]["icon"], json!({ "codicon": "file" }));
    assert!(files[0]["path"].as_str().unwrap().ends_with("a.txt"));
    let rx = s.host.request("tree.run", json!({ "view": "shelf.files", "item": files[0]["handle"] }));
    let deadline = Instant::now() + Duration::from_secs(20);
    let (id, params) = loop {
        s.seen.extend(s.host.poll());
        if let Some((id, params)) = s.seen.iter().find_map(|m| match m {
            Incoming::Request { id, method, params } if method == "window.showTextDocument" => Some((id.clone(), params.clone())),
            _ => None,
        }) {
            break (id, params);
        }
        assert!(Instant::now() < deadline, "the file was not opened; {:?}", rx.try_recv());
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!((params["line"].as_u64(), params["character"].as_u64()), (Some(1), Some(0)));
    s.host.respond(id, Ok(Value::Null));

    s.host.shutdown();
    let _ = std::fs::remove_dir_all(&work);
}
