//! `.vscode/tasks.json`: parse the tasks, expand the `${...}` variables and work out the program to run.
//! No UI here; the app opens a terminal for the result.

use std::path::Path;

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Task {
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    /// `options.cwd`, before variable expansion.
    pub cwd: Option<String>,
    /// `type: "shell"` (the default): the command line goes through the shell. `process` runs the program directly.
    pub shell: bool,
    /// `build`, `test` or none.
    pub group: Option<String>,
    pub is_default: bool,
    pub depends_on: Vec<String>,
}

/// The values behind `${workspaceFolder}`, `${file}` and friends.
#[derive(Clone, Debug)]
pub struct Context<'a> {
    pub workspace: &'a Path,
    pub file: Option<&'a Path>,
}

fn string_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    }
}

fn args_of(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned).or_else(|| x.get("value").and_then(Value::as_str).map(str::to_owned))).collect())
        .unwrap_or_default()
}

fn platform_key() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

/// The tasks in the text of a `tasks.json` (comments and trailing commas allowed). A top-level `command` with no
/// `tasks` list becomes one task; `windows` / `linux` / `osx` blocks override `command` and `args` on that system.
pub fn parse(text: &str) -> Result<Vec<Task>, String> {
    let root = crate::jsonc::parse(text)?;
    let default_shell = root.get("type").and_then(Value::as_str).map_or(true, |t| t != "process");
    let one = |t: &Value| -> Option<Task> {
        let platform = t.get(platform_key());
        let command = platform.and_then(|p| p.get("command")).or_else(|| t.get("command")).and_then(Value::as_str)?.to_owned();
        let args = args_of(platform.and_then(|p| p.get("args")).or_else(|| t.get("args")));
        let label = t.get("label").and_then(Value::as_str).map(str::to_owned).or_else(|| t.get("taskName").and_then(Value::as_str).map(str::to_owned)).unwrap_or_else(|| command.clone());
        let (group, is_default) = match t.get("group") {
            Some(Value::String(g)) => (Some(g.clone()), false),
            Some(g @ Value::Object(_)) => (g.get("kind").and_then(Value::as_str).map(str::to_owned), g.get("isDefault").and_then(Value::as_bool).unwrap_or(false)),
            _ => (None, false),
        };
        Some(Task {
            label,
            command,
            args,
            cwd: t.get("options").and_then(|o| o.get("cwd")).and_then(Value::as_str).map(str::to_owned),
            shell: t.get("type").and_then(Value::as_str).map_or(default_shell, |ty| ty != "process"),
            group,
            is_default,
            depends_on: string_list(t.get("dependsOn")),
        })
    };
    match root.get("tasks").and_then(Value::as_array) {
        Some(tasks) => Ok(tasks.iter().filter_map(one).collect()),
        None => Ok(one(&root).into_iter().collect()),
    }
}

/// Expand `${workspaceFolder}`, `${file}`, `${fileDirname}`, `${fileBasename}`, `${fileBasenameNoExtension}`,
/// `${fileExtname}`, `${relativeFile}`, `${cwd}`, `${pathSeparator}` and `${env:NAME}`. Unknown variables stay as written.
pub fn expand(text: &str, cx: &Context) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        let file = cx.file;
        let value: Option<String> = match name {
            "workspaceFolder" | "cwd" => Some(cx.workspace.to_string_lossy().into_owned()),
            "workspaceFolderBasename" => cx.workspace.file_name().map(|n| n.to_string_lossy().into_owned()),
            "file" => file.map(|f| f.to_string_lossy().into_owned()),
            "fileDirname" => file.and_then(Path::parent).map(|p| p.to_string_lossy().into_owned()),
            "fileBasename" => file.and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()),
            "fileBasenameNoExtension" => file.and_then(Path::file_stem).map(|n| n.to_string_lossy().into_owned()),
            "fileExtname" => file.and_then(Path::extension).map(|e| format!(".{}", e.to_string_lossy())),
            "relativeFile" => file.map(|f| f.strip_prefix(cx.workspace).unwrap_or(f).to_string_lossy().into_owned()),
            "pathSeparator" | "/" => Some(std::path::MAIN_SEPARATOR.to_string()),
            _ => name.strip_prefix("env:").map(|v| std::env::var(v).unwrap_or_default()),
        };
        match value {
            Some(v) => out.push_str(&v),
            None => {
                out.push_str("${");
                out.push_str(name);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains(|c: char| c.is_whitespace() || "\"'&|;<>()$`\\*?".contains(c)) {
        return arg.to_owned();
    }
    if cfg!(windows) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// The tasks to run for `label`: its `dependsOn` chain first (depth first, each once), then the task itself.
pub fn chain<'a>(tasks: &'a [Task], label: &str) -> Result<Vec<&'a Task>, String> {
    fn visit<'a>(tasks: &'a [Task], label: &str, stack: &mut Vec<String>, out: &mut Vec<&'a Task>) -> Result<(), String> {
        if out.iter().any(|t| t.label == label) {
            return Ok(());
        }
        if stack.iter().any(|l| l == label) {
            return Err(format!("task '{label}' depends on itself"));
        }
        let task = tasks.iter().find(|t| t.label == label).ok_or_else(|| format!("no task named '{label}'"))?;
        stack.push(label.to_owned());
        for dep in &task.depends_on {
            visit(tasks, dep, stack, out)?;
        }
        stack.pop();
        out.push(task);
        Ok(())
    }
    let mut out = Vec::new();
    visit(tasks, label, &mut Vec::new(), &mut out)?;
    Ok(out)
}

/// The default build task: the one marked `isDefault` in group `build`, else the first `build` task.
pub fn default_build(tasks: &[Task]) -> Option<&Task> {
    tasks.iter().find(|t| t.group.as_deref() == Some("build") && t.is_default).or_else(|| tasks.iter().find(|t| t.group.as_deref() == Some("build")))
}

/// What to spawn for a chain of tasks: the program, its arguments and the directory. Shell tasks go through the
/// system shell (`sh -c` / `cmd /C`) joined with `&&`; a lone `process` task runs directly.
pub fn invocation(tasks: &[&Task], cx: &Context) -> Option<(String, Vec<String>, std::path::PathBuf)> {
    let last = tasks.last()?;
    let cwd = last.cwd.as_ref().map(|c| std::path::PathBuf::from(expand(c, cx))).unwrap_or_else(|| cx.workspace.to_path_buf());
    if tasks.len() == 1 && !last.shell {
        return Some((expand(&last.command, cx), last.args.iter().map(|a| expand(a, cx)).collect(), cwd));
    }
    let line = tasks
        .iter()
        .map(|t| std::iter::once(expand(&t.command, cx)).chain(t.args.iter().map(|a| quote(&expand(a, cx)))).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" && ");
    Some(if cfg!(windows) { ("cmd".to_owned(), vec!["/C".to_owned(), line], cwd) } else { ("sh".to_owned(), vec!["-c".to_owned(), line], cwd) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SAMPLE: &str = r#"{
        // comment
        "version": "2.0.0",
        "tasks": [
            { "label": "build", "type": "shell", "command": "cargo", "args": ["build", "--release"], "group": { "kind": "build", "isDefault": true }, },
            { "label": "test", "command": "cargo test", "group": "test", "dependsOn": ["build"], "options": { "cwd": "${workspaceFolder}/sub" } },
            { "label": "run", "type": "process", "command": "./app", "args": [{ "value": "a b", "quoting": "strong" }] }
        ]
    }"#;

    #[test]
    fn parses_tasks_with_comments_groups_and_depends() {
        let t = parse(SAMPLE).unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].args, vec!["build", "--release"]);
        assert!(t[0].is_default && t[0].shell);
        assert_eq!(t[1].group.as_deref(), Some("test"));
        assert_eq!(t[1].depends_on, vec!["build"]);
        assert!(!t[2].shell);
        assert_eq!(t[2].args, vec!["a b"]);
        assert_eq!(default_build(&t).unwrap().label, "build");
    }

    #[test]
    fn a_top_level_command_is_one_task() {
        let t = parse(r#"{ "command": "make", "args": ["all"] }"#).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].label, "make");
    }

    #[test]
    fn variables_expand_and_unknown_ones_stay() {
        let ws = PathBuf::from("/w/proj");
        let file = PathBuf::from("/w/proj/src/main.rs");
        let cx = Context { workspace: &ws, file: Some(&file) };
        assert_eq!(expand("${workspaceFolder}/x ${fileBasename} ${fileBasenameNoExtension}${fileExtname} ${relativeFile}", &cx), "/w/proj/x main.rs main.rs src/main.rs");
        assert_eq!(expand("${nope} ${workspaceFolder", &cx), "${nope} ${workspaceFolder");
        assert_eq!(expand("${file}", &Context { workspace: &ws, file: None }), "${file}");
    }

    #[test]
    fn dependencies_run_first_and_cycles_are_refused() {
        let t = parse(SAMPLE).unwrap();
        let c = chain(&t, "test").unwrap();
        assert_eq!(c.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), vec!["build", "test"]);
        let mut cyc = t.clone();
        cyc[0].depends_on = vec!["test".into()];
        assert!(chain(&cyc, "test").is_err());
        assert!(chain(&t, "missing").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn shell_tasks_join_with_and_and_quote_arguments() {
        let t = parse(SAMPLE).unwrap();
        let ws = PathBuf::from("/w");
        let cx = Context { workspace: &ws, file: None };
        let (program, args, cwd) = invocation(&chain(&t, "test").unwrap(), &cx).unwrap();
        assert_eq!(program, "sh");
        assert_eq!(args[1], "cargo build --release && cargo test");
        assert_eq!(cwd, PathBuf::from("/w/sub"));
        let (p, a, _) = invocation(&chain(&t, "run").unwrap(), &cx).unwrap();
        assert_eq!((p.as_str(), a), ("./app", vec!["a b".to_owned()]));
    }
}
