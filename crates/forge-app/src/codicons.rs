//! Icons from VS Code's Codicons font (assets/fonts/codicon.ttf, CC BY 4.0, see assets/fonts/LICENSE-codicons.txt).
//! Each constant is the glyph for that icon; draw it with the `codicon` font family.
//! Generated from the font's own stylesheet, which also gives the names extensions use.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The icon an extension calls `name`, such as `add` or `sync~spin` (which does not turn here).
pub fn by_name(name: &str) -> Option<char> {
    static NAMES: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        // Lines such as `.codicon-add:before { content: "\ea60" }`.
        let rule = |line: &'static str| {
            let (name, rest) = line.strip_prefix(".codicon-")?.split_once(":before")?;
            let code = rest.split_once("\"\\")?.1.split('"').next()?;
            Some((name, char::from_u32(u32::from_str_radix(code, 16).ok()?)?))
        };
        include_str!("../../../assets/fonts/codicon.css").lines().filter_map(rule).collect()
    });
    names.get(name.split('~').next().unwrap_or(name)).copied()
}

pub const PREVIEW: char = '\u{eb2f}';
pub const ATTACH: char = '\u{ec34}';
pub const FILE_MEDIA: char = '\u{eaea}';
pub const GO_TO_FILE: char = '\u{ea94}';
pub const ARROW_LEFT: char = '\u{ea9b}';
pub const ARROW_RIGHT: char = '\u{ea9c}';
pub const LAYOUT_SIDEBAR_LEFT: char = '\u{ebf3}';
pub const LAYOUT_SIDEBAR_LEFT_OFF: char = '\u{ec02}';
pub const LAYOUT_PANEL: char = '\u{ebf2}';
pub const SETTINGS_GEAR: char = '\u{eb51}';
pub const MENU: char = '\u{eb94}';
pub const TERMINAL: char = '\u{ea85}';
pub const FOLDER_OPENED: char = '\u{eaf7}';
pub const NEW_FILE: char = '\u{ea7f}';
pub const NEW_FOLDER: char = '\u{ea80}';
pub const COLLAPSE_ALL: char = '\u{eac5}';
pub const FILES: char = '\u{eaf0}';
pub const SEARCH: char = '\u{ea6d}';
pub const SOURCE_CONTROL: char = '\u{ea68}';
pub const SPARKLE: char = '\u{ec10}';
pub const CHECK: char = '\u{eab2}';
pub const REFRESH: char = '\u{eb37}';
pub const ELLIPSIS: char = '\u{ea7c}';
pub const SYNC: char = '\u{ea77}';
pub const CHEVRON_DOWN: char = '\u{eab4}';
pub const CHEVRON_RIGHT: char = '\u{eab6}';
pub const CLOUD_UPLOAD: char = '\u{eac3}';
pub const GIT_BRANCH: char = '\u{ec6f}';
pub const OPEN_PREVIEW: char = '\u{eb28}';
pub const SPLIT_HORIZONTAL: char = '\u{eb56}';
pub const CLOSE: char = '\u{ea76}';
pub const CHROME_CLOSE: char = '\u{eab8}';
pub const CHROME_MAXIMIZE: char = '\u{eab9}';
pub const CHROME_MINIMIZE: char = '\u{eaba}';
pub const CHROME_RESTORE: char = '\u{eabb}';
pub const CIRCLE_FILLED: char = '\u{ea71}';
pub const CASE_SENSITIVE: char = '\u{eab1}';
pub const WHOLE_WORD: char = '\u{eb7e}';
pub const REGEX: char = '\u{eb38}';
pub const ARROW_UP: char = '\u{eaa1}';
pub const ARROW_DOWN: char = '\u{ea9a}';
pub const DEBUG_CONTINUE: char = '\u{eacf}';
pub const DEBUG_STEP_OVER: char = '\u{ead6}';
pub const DEBUG_STEP_INTO: char = '\u{ead4}';
pub const DEBUG_STEP_OUT: char = '\u{ead5}';
pub const DEBUG_STOP: char = '\u{ead7}';
pub const ADD: char = '\u{ea60}';
pub const REMOVE: char = '\u{eb3b}';
pub const DISCARD: char = '\u{eae2}';
pub const ERROR: char = '\u{ea87}';
pub const WARNING: char = '\u{ea6c}';
pub const INFO: char = '\u{ea74}';
pub const EXTENSIONS: char = '\u{eae6}';
pub const PINNED: char = '\u{eba0}';
pub const TRASH: char = '\u{ea81}';
pub const CLOUD_DOWNLOAD: char = '\u{eac2}';

// The Claude chat.
pub const CHAT_SPARKLE: char = '\u{ec4f}';
pub const SEND: char = '\u{ec0f}';
pub const COPY: char = '\u{ebcc}';
pub const EDIT: char = '\u{ea73}';
pub const EYE: char = '\u{ea70}';
pub const GLOBE: char = '\u{eb01}';
pub const TOOLS: char = '\u{eb6d}';
pub const HISTORY: char = '\u{ea82}';
pub const DIFF: char = '\u{eae1}';

// Kinds of symbols, in the outline.
pub const SYMBOL_CLASS: char = '\u{eb5b}';
pub const SYMBOL_CONSTANT: char = '\u{eb5d}';
pub const SYMBOL_ENUM: char = '\u{ea95}';
pub const SYMBOL_ENUM_MEMBER: char = '\u{eb5e}';
pub const SYMBOL_FIELD: char = '\u{eb5f}';
pub const SYMBOL_HEADING: char = '\u{ea90}';
pub const SYMBOL_INTERFACE: char = '\u{eb61}';
pub const SYMBOL_METHOD: char = '\u{ea8c}';
pub const SYMBOL_MISC: char = '\u{eb63}';
pub const SYMBOL_NAMESPACE: char = '\u{ea8b}';
pub const SYMBOL_STRUCT: char = '\u{ea91}';
pub const SYMBOL_TYPE: char = '\u{ea92}';
pub const SYMBOL_VARIABLE: char = '\u{ea88}';
pub const SYMBOL_PROPERTY: char = '\u{eb65}';
pub const SYMBOL_KEYWORD: char = '\u{eb62}';
pub const SYMBOL_SNIPPET: char = '\u{eb66}';
pub const SYMBOL_STRING: char = '\u{eb8d}';
pub const SYMBOL_FILE: char = '\u{eb60}';
pub const SYMBOL_RULER: char = '\u{ea96}';
pub const SYMBOL_COLOR: char = '\u{eb5c}';
pub const SYMBOL_EVENT: char = '\u{ea86}';
pub const SYMBOL_OPERATOR: char = '\u{eb64}';
pub const ZOOM_IN: char = '\u{eb81}';
pub const ZOOM_OUT: char = '\u{eb82}';
pub const DEBUG_ALT: char = '\u{eb91}';
pub const BEAKER: char = '\u{ea79}';
pub const REFERENCES: char = '\u{eb36}';
pub const GIT_COMMIT: char = '\u{eafc}';
