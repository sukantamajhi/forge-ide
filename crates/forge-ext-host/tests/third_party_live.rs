//! Real third-party extensions from Open VSX run in the real extension host under real Node. Skipped when Node or
//! Open VSX is unavailable. These are the compatibility checks the extension plan asked for: what works is asserted,
//! what does not is printed so it can be fixed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use forge_ext_host::host::{find_node, install_host_files, ActivationEvent, ExtHost, Incoming};
use forge_ext_host::{discover, openvsx, vsix::install_vsix, Extension};
use serde_json::{json, Value};

fn install(id: &str, extensions: &Path) -> Option<Extension> {
    let listing = match openvsx::lookup(id) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("skipped: Open VSX is not reachable ({e})");
            return None;
        }
    };
    let vsix = extensions.parent().unwrap().join(format!("{id}.vsix"));
    openvsx::download(&listing, &vsix).expect("download and checksum");
    Some(install_vsix(&vsix, extensions).expect("install"))
}

fn pump(host: &mut ExtHost, seen: &mut Vec<Incoming>, what: &str, mut done: impl FnMut(&mut ExtHost, &[Incoming]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        seen.extend(host.poll());
        if done(host, seen) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}; saw {} messages, last: {:#?}", seen.len(), seen.iter().rev().take(8).collect::<Vec<_>>());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ask(host: &mut ExtHost, seen: &mut Vec<Incoming>, method: &str, params: Value) -> Result<Value, String> {
    let rx = host.request(method, params);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        seen.extend(host.poll());
        if let Ok(r) = rx.try_recv() {
            return r;
        }
        assert!(Instant::now() < deadline, "no answer to {method}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Apply LSP-shaped edits (ASCII text, positions in characters) back to front.
fn apply_edits(text: &str, edits: &[Value]) -> String {
    let offset = |pos: &Value| -> usize {
        let (line, ch) = (pos["line"].as_u64().unwrap() as usize, pos["character"].as_u64().unwrap() as usize);
        text.split_inclusive('\n').take(line).map(str::len).sum::<usize>() + ch
    };
    let mut ranges: Vec<(usize, usize, &str)> = edits.iter().map(|e| (offset(&e["range"]["start"]), offset(&e["range"]["end"]), e["newText"].as_str().unwrap())).collect();
    ranges.sort_by_key(|r| std::cmp::Reverse(r.0));
    let mut out = text.to_owned();
    for (start, end, new) in ranges {
        out.replace_range(start..end, new);
    }
    out
}

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("forge-third-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("extensions")).unwrap();
    dir
}

#[test]
fn dracula_installs_and_its_themes_are_valid_json_with_colors() {
    let dir = work_dir("dracula");
    let Some(ext) = install("dracula-theme.theme-dracula", &dir.join("extensions")) else { return };
    assert!(!ext.needs_node_host() || ext.manifest.main.is_some() || !ext.manifest.contributes.themes.is_empty());
    let mut total = 0;
    for theme in &ext.manifest.contributes.themes {
        let path = ext.resolve(&theme.path).expect("a confined theme path");
        let text = std::fs::read_to_string(&path).unwrap();
        let json: Value = serde_json::from_str(&text).expect("Dracula's theme files are plain JSON");
        assert!(json["colors"].as_object().is_some_and(|c| c.len() > 50), "{} has workbench colors", theme.label);
        assert!(json["tokenColors"].as_array().is_some_and(|t| !t.is_empty()), "{} has token colors", theme.label);
        total += 1;
    }
    assert!(total >= 1);
    eprintln!("dracula: {} theme(s), needs Node host: {}", total, ext.needs_node_host());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prettier_activates_and_formats_a_file_through_the_provider_api() {
    let Some(node) = find_node() else {
        eprintln!("skipped: node is not installed");
        return;
    };
    let dir = work_dir("prettier");
    let Some(ext) = install("esbenp.prettier-vscode", &dir.join("extensions")) else { return };
    eprintln!("prettier {} main={:?} activation={:?}", ext.manifest.version, ext.manifest.main, ext.manifest.activation_events);

    let script = install_host_files(&dir.join("host")).unwrap();
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let file = project.join("messy.js");
    let messy = "const   a = {b:1,\n  c:[1,2,3]}\nfunction  f( x ){return x+1}\n";
    std::fs::write(&file, messy).unwrap();
    std::fs::write(project.join("package.json"), "{}").unwrap();

    let mut host = ExtHost::start(&node, &script, &project).unwrap();
    let mut seen = Vec::new();
    pump(&mut host, &mut seen, "ready", |_, s| s.iter().any(|m| matches!(m, Incoming::Notification { method, .. } if method == "ready")));
    let (extensions, _) = discover(&dir.join("extensions")).unwrap();
    let descriptions: Vec<Value> = extensions.iter().map(|e| e.host_description()).collect();
    ask(&mut host, &mut seen, "init", json!({ "extensions": descriptions, "settings": {}, "folders": [project.to_string_lossy()], "languages": ["javascript", "typescript", "json", "css"], "storageDir": dir.join("storage").to_string_lossy() })).expect("init");

    host.notify("doc.open", json!({ "path": file.to_string_lossy(), "languageId": "javascript", "version": 1, "text": messy }));
    let activation = ask(&mut host, &mut seen, "activate", json!({ "id": ext.id() }));
    eprintln!("prettier activation: {activation:?}");
    for m in seen.iter() {
        if let Incoming::Notification { method, params } = m {
            if method == "log" && params["level"] != "info" {
                eprintln!("  [prettier log {}] {}", params["level"], params["text"]);
            }
            if method == "extension.error" {
                eprintln!("  [extension.error] {params}");
            }
        }
    }
    activation.expect("Prettier activates");

    pump(&mut host, &mut seen, "a formatting provider", |_, s| s.iter().any(|m| matches!(m, Incoming::Notification { method, params } if method == "providers.changed" && params["kinds"].as_array().is_some_and(|k| k.iter().any(|x| x == "formatting")))));
    let answer = ask(&mut host, &mut seen, "provide.formatting", json!({ "path": file.to_string_lossy(), "tabSize": 2, "insertSpaces": true })).expect("provide.formatting");
    eprintln!("prettier formatting answer: {answer}");
    assert_eq!(answer["handled"], true);
    let edits = answer["result"].as_array().expect("an edit list");
    assert!(!edits.is_empty(), "Prettier changed the messy file");
    // Prettier's extension answers with a minimal edit, not the whole file: apply the edits and compare the result.
    let formatted = apply_edits(messy, edits);
    assert_eq!(formatted, "const a = { b: 1, c: [1, 2, 3] };\nfunction f(x) {\n  return x + 1;\n}\n");

    // Prettier also registers range formatting and code actions; both are reachable.
    let kinds = seen.iter().rev().find_map(|m| match m { Incoming::Notification { method, params } if method == "providers.changed" => Some(params["kinds"].clone()), _ => None }).unwrap();
    eprintln!("prettier provider kinds: {kinds}");
    assert!(kinds.as_array().unwrap().iter().any(|k| k == "rangeFormatting"), "{kinds}");
    let range = ask(&mut host, &mut seen, "provide.rangeFormatting", json!({ "path": file.to_string_lossy(), "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 5 }, "tabSize": 2, "insertSpaces": true })).expect("provide.rangeFormatting");
    eprintln!("prettier range answer: {range}");
    assert_eq!(range["handled"], true);
    let actions = ask(&mut host, &mut seen, "provide.codeActions", json!({ "path": file.to_string_lossy(), "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } })).expect("provide.codeActions");
    eprintln!("prettier code actions answer: {actions}");
    assert!(actions["result"].is_array());
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(dead_code)]
fn _unused(_: ActivationEvent) {}
