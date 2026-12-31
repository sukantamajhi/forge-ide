//! What the system that Bracer came with wants said. A Linux distribution that ships Bracer puts `distribution.json` into
//! `share/bracer`, beside the `bin` that holds the program. Every line is optional:
//!
//! ```json
//! { "updates": "It is updated together with the system.", "node": "Install Node.js in Software." }
//! ```

use std::path::Path;
use std::sync::OnceLock;

use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Distribution {
    /// How Bracer is updated. "Check for Updates" then says this instead of asking GitHub.
    pub updates: Option<String>,
    /// How to get Node.js, which most language servers need.
    pub node: Option<String>,
}

fn parse(text: &str) -> Distribution {
    let json: Value = serde_json::from_str(text).unwrap_or_default();
    let line = |key: &str| json.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    Distribution { updates: line("updates"), node: line("node") }
}

fn beside(exe: &Path) -> Option<Distribution> {
    let file = exe.parent()?.parent()?.join("share").join("bracer").join("distribution.json");
    std::fs::read_to_string(file).ok().map(|text| parse(&text))
}

/// Empty for a Bracer that did not come with the system.
pub fn get() -> &'static Distribution {
    static FOUND: OnceLock<Distribution> = OnceLock::new();
    FOUND.get_or_init(|| std::env::current_exe().ok().filter(|_| cfg!(target_os = "linux")).and_then(|exe| beside(&exe)).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_found_beside_the_program_and_may_say_little_or_nothing() {
        let top = std::env::temp_dir().join(format!("bracer-distribution-{}", std::process::id()));
        std::fs::create_dir_all(top.join("share/bracer")).unwrap();
        let exe = top.join("bin").join("bracer");
        assert_eq!(beside(&exe), None);
        std::fs::write(top.join("share/bracer/distribution.json"), r#"{ "updates": "With the system.", "node": " " }"#).unwrap();
        let found = beside(&exe);
        let _ = std::fs::remove_dir_all(&top);
        assert_eq!(found, Some(Distribution { updates: Some("With the system.".to_owned()), node: None }));
        for bad in ["", "[]", "not json", r#"{ "updates": 3 }"#] {
            assert_eq!(parse(bad), Distribution::default(), "{bad}");
        }
    }
}
