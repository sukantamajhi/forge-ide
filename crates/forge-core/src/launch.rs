//! `.vscode/launch.json`: the debug configurations, with `${...}` variables expanded. Only `request: "launch"`
//! configurations for Python, Node and Rust (LLDB) are usable; others are listed with the reason they cannot run.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::tasks::{expand, Context};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Python,
    Node,
    /// CodeLLDB (`lldb` / `codelldb`).
    Lldb,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub name: String,
    pub kind: Option<Kind>,
    pub request: String,
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub stop_on_entry: bool,
    pub pre_launch_task: Option<String>,
}

impl Config {
    /// Why this configuration cannot be started, if it cannot.
    pub fn unsupported(&self) -> Option<String> {
        if self.kind.is_none() {
            return Some("its debugger type is not one Bracer has (python, node, lldb)".to_owned());
        }
        if self.request != "launch" {
            return Some(format!("only \"launch\" is supported, not \"{}\"", self.request));
        }
        None
    }

    /// The `launch` request arguments this configuration adds to (and overrides in) Bracer's defaults, variables expanded.
    pub fn overrides(&self, cx: &Context) -> Value {
        let mut m = Map::new();
        if !self.args.is_empty() {
            m.insert("args".into(), json!(self.args.iter().map(|a| expand(a, cx)).collect::<Vec<_>>()));
        }
        if let Some(cwd) = &self.cwd {
            m.insert("cwd".into(), json!(expand(cwd, cx)));
        }
        if !self.env.is_empty() {
            m.insert("env".into(), json!(self.env.iter().map(|(k, v)| (k.clone(), expand(v, cx))).collect::<BTreeMap<_, _>>()));
        }
        if self.stop_on_entry {
            m.insert("stopOnEntry".into(), json!(true));
        }
        Value::Object(m)
    }

    pub fn program_path(&self, cx: &Context) -> Option<String> {
        self.program.as_ref().map(|p| expand(p, cx))
    }
}

fn kind_of(ty: &str) -> Option<Kind> {
    match ty {
        "python" | "debugpy" => Some(Kind::Python),
        "node" | "pwa-node" => Some(Kind::Node),
        "lldb" | "codelldb" => Some(Kind::Lldb),
        _ => None,
    }
}

pub fn parse(text: &str) -> Result<Vec<Config>, String> {
    let root = crate::jsonc::parse(text)?;
    let list = root.get("configurations").and_then(Value::as_array).ok_or("launch.json has no \"configurations\" list")?;
    Ok(list
        .iter()
        .filter_map(|c| {
            let name = c.get("name")?.as_str()?.to_owned();
            Some(Config {
                name,
                kind: c.get("type").and_then(Value::as_str).and_then(kind_of),
                request: c.get("request").and_then(Value::as_str).unwrap_or("launch").to_owned(),
                program: c.get("program").and_then(Value::as_str).map(str::to_owned),
                args: c.get("args").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                cwd: c.get("cwd").and_then(Value::as_str).map(str::to_owned),
                env: c.get("env").and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned()))).collect()).unwrap_or_default(),
                stop_on_entry: c.get("stopOnEntry").and_then(Value::as_bool).unwrap_or(false),
                pre_launch_task: c.get("preLaunchTask").and_then(Value::as_str).map(str::to_owned),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SAMPLE: &str = r#"{
        // comment
        "version": "0.2.0",
        "configurations": [
            { "name": "Run app", "type": "python", "request": "launch", "program": "${workspaceFolder}/app.py", "args": ["--n", "${fileBasename}"], "env": { "A": "${workspaceFolder}" }, "stopOnEntry": true, },
            { "name": "Attach", "type": "node", "request": "attach", "port": 9229 },
            { "name": "Chrome", "type": "chrome", "request": "launch", "url": "http://localhost" },
            { "name": "Rust", "type": "lldb", "request": "launch", "program": "${workspaceFolder}/target/debug/x", "preLaunchTask": "build" },
            { "no": "name" }
        ]
    }"#;

    #[test]
    fn configurations_are_parsed_with_their_support_status() {
        let c = parse(SAMPLE).unwrap();
        assert_eq!(c.len(), 4);
        assert_eq!(c[0].kind, Some(Kind::Python));
        assert!(c[0].unsupported().is_none());
        assert!(c[1].unsupported().unwrap().contains("attach"));
        assert!(c[2].unsupported().unwrap().contains("type"));
        assert_eq!(c[3].kind, Some(Kind::Lldb));
        assert_eq!(c[3].pre_launch_task.as_deref(), Some("build"));
    }

    #[test]
    fn overrides_expand_variables() {
        let c = parse(SAMPLE).unwrap();
        let ws = PathBuf::from("/w");
        let file = PathBuf::from("/w/src/main.py");
        let cx = Context { workspace: &ws, file: Some(&file) };
        assert_eq!(c[0].program_path(&cx).as_deref(), Some("/w/app.py"));
        let o = c[0].overrides(&cx);
        assert_eq!(o["args"], json!(["--n", "main.py"]));
        assert_eq!(o["env"]["A"], json!("/w"));
        assert_eq!(o["stopOnEntry"], json!(true));
        assert!(o.get("cwd").is_none());
    }

    #[test]
    fn a_file_without_configurations_is_an_error() {
        assert!(parse(r#"{ "version": "0.2.0" }"#).is_err());
    }
}
