//! The test explorer's engine: find tests in a project, say how to run them, and read the results.
//! Rust (`cargo test`) and Python (`pytest`) are supported. Discovery is a text scan, not a compiler pass, so
//! macro-generated tests are not found and exotic layouts may be mis-named; running shows what really happens.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framework {
    Rust,
    Python,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    NotRun,
    Running,
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestItem {
    pub framework: Framework,
    /// The name shown (`tests::adds` or `TestMath::test_add`).
    pub name: String,
    pub file: PathBuf,
    /// 0-based line of the `fn` / `def`.
    pub line: usize,
    /// What identifies it to the runner: the full Rust path, or the pytest node id.
    pub id: String,
    /// Rust only: the package (`-p`) and the integration-test target (`--test`), if any.
    pub package: Option<String>,
    pub target: Option<String>,
    pub status: Status,
}

/// What to run: a program, its arguments and the directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPlan {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

fn skip_dir(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "target" | "node_modules" | "dist" | "build" | "venv" | "__pycache__" | "site-packages")
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, limit: usize) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= limit {
            return;
        }
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        match e.file_type() {
            Ok(t) if t.is_dir() && !skip_dir(&name) => walk(&path, out, limit),
            Ok(t) if t.is_file() => out.push(path),
            _ => {}
        }
    }
}

/// The package name and directory of the Cargo crate that holds `file`.
fn crate_of(file: &Path, root: &Path, cache: &mut HashMap<PathBuf, Option<String>>) -> Option<(PathBuf, String)> {
    let mut dir = file.parent()?;
    loop {
        if dir.join("Cargo.toml").is_file() {
            let name = cache
                .entry(dir.to_path_buf())
                .or_insert_with(|| {
                    let text = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
                    let pkg = text.split("[package]").nth(1)?;
                    pkg.lines().take_while(|l| !l.trim_start().starts_with('[')).find_map(|l| {
                        let l = l.trim();
                        let rest = l.strip_prefix("name")?.trim_start().strip_prefix('=')?.trim();
                        Some(rest.trim_matches('"').to_owned())
                    })
                })
                .clone();
            // A workspace root has no [package]; keep climbing only until the project root.
            if let Some(n) = name {
                return Some((dir.to_path_buf(), n));
            }
        }
        if dir == root {
            return None;
        }
        dir = dir.parent()?;
    }
}

/// The module path of a Rust source file inside its crate (`src/a/b.rs` is `a::b`), or None for an integration test.
fn module_of(file: &Path, crate_dir: &Path) -> (Vec<String>, Option<String>) {
    let rel = file.strip_prefix(crate_dir).unwrap_or(file);
    let parts: Vec<String> = rel.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    if parts.first().map(String::as_str) == Some("tests") && parts.len() == 2 {
        return (Vec::new(), Some(parts[1].trim_end_matches(".rs").to_owned()));
    }
    let mut path: Vec<String> = parts.into_iter().skip_while(|p| p == "src").collect();
    if let Some(last) = path.pop() {
        let stem = last.trim_end_matches(".rs");
        if !matches!(stem, "lib" | "main" | "mod") {
            path.push(stem.to_owned());
        }
    }
    (path, None)
}

/// Tests in the text of a Rust file: `#[test]` (also `#[tokio::test]`, `#[rstest]`...) functions, with the inline
/// `mod` blocks they sit in. Returns `(module path inside the file, name, 0-based line)`.
pub fn scan_rust(text: &str) -> Vec<(Vec<String>, String, usize)> {
    let mut found = Vec::new();
    let mut depth: i32 = 0;
    let mut mods: Vec<(String, i32)> = Vec::new();
    let mut pending = false;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with("//") {
            continue;
        }
        let is_attr = line.starts_with("#[");
        if is_attr && (line == "#[test]" || line.starts_with("#[test ") || line.contains("::test") && line.starts_with("#[") && !line.contains("cfg") || line.starts_with("#[rstest")) {
            pending = true;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let after_pub = words.iter().position(|w| *w == "mod").filter(|&i| words[..i].iter().all(|w| w.starts_with("pub")));
        if let Some(i) = after_pub {
            if let Some(name) = words.get(i + 1).map(|w| w.trim_end_matches('{').trim_end_matches(';')) {
                if line.contains('{') {
                    mods.push((name.to_owned(), depth));
                }
            }
        }
        if pending && !is_attr {
            if let Some(at) = line.find("fn ") {
                let name: String = line[at + 3..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if !name.is_empty() {
                    found.push((mods.iter().map(|m| m.0.clone()).collect(), name, n));
                }
                pending = false;
            }
        }
        for c in line.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
        }
        while mods.last().is_some_and(|(_, d)| depth <= *d) {
            mods.pop();
        }
    }
    found
}

/// Tests in the text of a Python file: `test_*` functions and the `test_*` methods of `Test*` classes.
/// Returns `(class, name, 0-based line)`.
pub fn scan_python(text: &str) -> Vec<(Option<String>, String, usize)> {
    let mut found = Vec::new();
    let mut class: Option<(String, usize)> = None;
    for (n, raw) in text.lines().enumerate() {
        let indent = raw.len() - raw.trim_start().len();
        let line = raw.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if class.as_ref().is_some_and(|(_, i)| indent <= *i) {
            class = None;
        }
        if let Some(rest) = line.strip_prefix("class ") {
            let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if name.starts_with("Test") {
                class = Some((name, indent));
            }
            continue;
        }
        let def = line.strip_prefix("async def ").or_else(|| line.strip_prefix("def "));
        if let Some(rest) = def {
            let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if name.starts_with("test") {
                match &class {
                    Some((c, i)) if indent > *i => found.push((Some(c.clone()), name, n)),
                    None if indent == 0 => found.push((None, name, n)),
                    _ => {}
                }
            }
        }
    }
    found
}

/// Find the tests under `root` (at most `limit` files are looked at).
pub fn discover(root: &Path, limit: usize) -> Vec<TestItem> {
    let mut files = Vec::new();
    walk(root, &mut files, limit);
    let mut cache = HashMap::new();
    let mut items = Vec::new();
    for file in files {
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
        let fname = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
        match ext {
            "rs" => {
                let Ok(text) = std::fs::read_to_string(&file) else { continue };
                if !text.contains("test") {
                    continue;
                }
                let Some((crate_dir, package)) = crate_of(&file, root, &mut cache) else { continue };
                let (base, target) = module_of(&file, &crate_dir);
                for (inline, name, line) in scan_rust(&text) {
                    let mut path = base.clone();
                    path.extend(inline);
                    path.push(name);
                    let id = path.join("::");
                    items.push(TestItem { framework: Framework::Rust, name: id.clone(), file: file.clone(), line, id, package: Some(package.clone()), target: target.clone(), status: Status::NotRun });
                }
            }
            "py" if fname.starts_with("test_") || fname.ends_with("_test.py") => {
                let Ok(text) = std::fs::read_to_string(&file) else { continue };
                let rel = file.strip_prefix(root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
                for (class, name, line) in scan_python(&text) {
                    let shown = class.as_ref().map(|c| format!("{c}::{name}")).unwrap_or_else(|| name.clone());
                    items.push(TestItem { framework: Framework::Python, name: shown.clone(), file: file.clone(), line, id: format!("{rel}::{shown}"), package: None, target: None, status: Status::NotRun });
                }
            }
            _ => {}
        }
    }
    items
}

/// How to run `tests` (all of one framework). An empty slice means every test of that framework.
pub fn plan(framework: Framework, tests: &[&TestItem], root: &Path, python: &str) -> RunPlan {
    match framework {
        Framework::Rust => {
            let mut args = vec!["test".to_owned()];
            if tests.is_empty() {
                args.extend(["--workspace".into(), "--no-fail-fast".into()]);
            } else {
                let mut pkgs: Vec<&str> = tests.iter().filter_map(|t| t.package.as_deref()).collect();
                pkgs.sort_unstable();
                pkgs.dedup();
                for p in pkgs {
                    args.extend(["-p".into(), p.to_owned()]);
                }
                let mut targets: Vec<&str> = tests.iter().filter_map(|t| t.target.as_deref()).collect();
                targets.sort_unstable();
                targets.dedup();
                // Only an integration-test-only selection can be narrowed to those targets.
                if targets.len() == 1 && tests.iter().all(|t| t.target.is_some()) {
                    args.extend(["--test".into(), targets[0].to_owned()]);
                }
                args.push("--no-fail-fast".into());
                args.push("--".into());
                args.push("--exact".into());
                args.extend(tests.iter().map(|t| t.id.clone()));
            }
            RunPlan { program: "cargo".into(), args, cwd: root.to_path_buf() }
        }
        Framework::Python => {
            let mut args: Vec<String> = ["-m", "pytest", "-v", "-p", "no:cacheprovider"].iter().map(|s| (*s).to_owned()).collect();
            args.extend(tests.iter().map(|t| t.id.clone()));
            RunPlan { program: python.to_owned(), args, cwd: root.to_path_buf() }
        }
    }
}

/// Read the output of a run: `(test id as printed, status)` for each result line.
pub fn parse_results(framework: Framework, output: &str) -> Vec<(String, Status)> {
    let mut out = Vec::new();
    for line in output.lines() {
        match framework {
            Framework::Rust => {
                let Some(rest) = line.strip_prefix("test ") else { continue };
                let Some((name, result)) = rest.rsplit_once(" ... ") else { continue };
                let status = match result.trim() {
                    "ok" => Status::Passed,
                    "FAILED" => Status::Failed,
                    "ignored" => Status::Skipped,
                    r if r.starts_with("ignored") => Status::Skipped,
                    _ => continue,
                };
                out.push((name.trim().to_owned(), status));
            }
            Framework::Python => {
                let Some((id, rest)) = line.split_once(' ') else { continue };
                if !id.contains("::") {
                    continue;
                }
                let status = match rest.split_whitespace().next() {
                    Some("PASSED") => Status::Passed,
                    Some("FAILED" | "ERROR") => Status::Failed,
                    Some("SKIPPED" | "XFAIL" | "XPASS") => Status::Skipped,
                    _ => continue,
                };
                out.push((id.to_owned(), status));
            }
        }
    }
    out
}

/// Put parsed results on the items. A Rust result name matches an item whose id it equals (integration tests print
/// the bare path; unit tests the module path), so identical names in two packages both get the result.
pub fn apply_results(items: &mut [TestItem], framework: Framework, results: &[(String, Status)]) -> usize {
    let mut applied = 0;
    for item in items.iter_mut().filter(|i| i.framework == framework) {
        if let Some((_, s)) = results.iter().rev().find(|(name, _)| *name == item.id) {
            item.status = *s;
            applied += 1;
        }
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: &str = r#"
fn helper() {}

#[test]
fn top_level() {}

mod inner {
    #[test]
    fn deep() {}

    mod more {
        #[tokio::test]
        async fn async_one() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn ignored_one() {}

    fn not_a_test() {}
}
"#;

    #[test]
    fn rust_tests_are_found_with_their_inline_modules() {
        let found = scan_rust(RUST);
        let names: Vec<String> = found.iter().map(|(m, n, _)| m.iter().chain(std::iter::once(n)).cloned().collect::<Vec<_>>().join("::")).collect();
        assert_eq!(names, vec!["top_level", "inner::deep", "inner::more::async_one", "tests::ignored_one"]);
        assert_eq!(found[0].2, 4);
    }

    #[test]
    fn python_tests_include_class_methods() {
        let py = "def helper(): pass\n\ndef test_a():\n    pass\n\nclass TestMath:\n    def test_add(self):\n        pass\n    def helper(self):\n        pass\n\nclass Other:\n    def test_not_collected(self):\n        pass\n\nasync def test_async():\n    pass\n";
        let f = scan_python(py);
        let got: Vec<(Option<&str>, &str)> = f.iter().map(|(c, n, _)| (c.as_deref(), n.as_str())).collect();
        assert_eq!(got, vec![(None, "test_a"), (Some("TestMath"), "test_add"), (None, "test_async")]);
    }

    #[test]
    fn module_paths_follow_the_file_layout() {
        let c = Path::new("/p/crate");
        assert_eq!(module_of(Path::new("/p/crate/src/lib.rs"), c).0, Vec::<String>::new());
        assert_eq!(module_of(Path::new("/p/crate/src/a/b.rs"), c).0, vec!["a", "b"]);
        assert_eq!(module_of(Path::new("/p/crate/src/a/mod.rs"), c).0, vec!["a"]);
        assert_eq!(module_of(Path::new("/p/crate/tests/api.rs"), c), (Vec::new(), Some("api".to_owned())));
    }

    #[test]
    fn discovery_reads_a_real_project_on_disk() {
        let dir = std::env::temp_dir().join(format!("forge-testing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n").unwrap();
        std::fs::write(dir.join("src/lib.rs"), "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n").unwrap();
        std::fs::write(dir.join("tests/api.rs"), "#[test]\nfn works() {}\n").unwrap();
        std::fs::write(dir.join("target/skip.rs"), "#[test]\nfn nope() {}\n").unwrap();
        std::fs::write(dir.join("test_app.py"), "def test_one():\n    pass\n").unwrap();
        let items = discover(&dir, 1000);
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        assert!(ids.contains(&"tests::adds") && ids.contains(&"works") && ids.contains(&"test_app.py::test_one"), "{ids:?}");
        assert!(!ids.contains(&"nope"));
        let works = items.iter().find(|i| i.id == "works").unwrap();
        assert_eq!((works.package.as_deref(), works.target.as_deref()), (Some("demo"), Some("api")));
        let one = items.iter().find(|i| i.id == "tests::adds").unwrap();
        let p = plan(Framework::Rust, &[one], &dir, "python3");
        assert_eq!(p.args, vec!["test", "-p", "demo", "--no-fail-fast", "--", "--exact", "tests::adds"]);
        let pw = plan(Framework::Rust, &[works], &dir, "python3");
        assert!(pw.args.windows(2).any(|w| w == ["--test", "api"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn results_are_read_from_cargo_and_pytest_output() {
        let cargo = "running 3 tests\ntest tests::adds ... ok\ntest tests::bad ... FAILED\ntest tests::slow ... ignored, takes long\ntest result: FAILED. 1 passed\n";
        let r = parse_results(Framework::Rust, cargo);
        assert_eq!(r, vec![("tests::adds".into(), Status::Passed), ("tests::bad".into(), Status::Failed), ("tests::slow".into(), Status::Skipped)]);
        let py = "collected 2 items\ntest_app.py::test_one PASSED                [ 50%]\ntest_app.py::TestMath::test_add FAILED  [100%]\n=== 1 failed ===\n";
        let r = parse_results(Framework::Python, py);
        assert_eq!(r, vec![("test_app.py::test_one".into(), Status::Passed), ("test_app.py::TestMath::test_add".into(), Status::Failed)]);
    }

    #[test]
    fn results_land_on_the_matching_items() {
        let mk = |id: &str| TestItem { framework: Framework::Rust, name: id.into(), file: PathBuf::new(), line: 0, id: id.into(), package: None, target: None, status: Status::NotRun };
        let mut items = vec![mk("a::x"), mk("b::y")];
        let n = apply_results(&mut items, Framework::Rust, &[("a::x".into(), Status::Failed)]);
        assert_eq!((n, items[0].status, items[1].status), (1, Status::Failed, Status::NotRun));
    }
}
