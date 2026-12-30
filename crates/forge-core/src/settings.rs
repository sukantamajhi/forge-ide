//! `settings.json`: a small, forgiving subset of VS Code's user settings.

use std::path::PathBuf;

use serde_json::Value;

/// `files.autoSave`: when edited files are saved without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoSave {
    #[default]
    Off,
    /// A file is saved once it has not changed for `files.autoSaveDelay` milliseconds.
    AfterDelay,
    /// A file is saved when you switch to another tab or leave the editor.
    OnFocusChange,
}

impl AutoSave {
    pub fn id(self) -> &'static str {
        match self {
            AutoSave::Off => "off",
            AutoSave::AfterDelay => "afterDelay",
            AutoSave::OnFocusChange => "onFocusChange",
        }
    }

    pub fn from_id(id: &str) -> Option<AutoSave> {
        Some(match id {
            "off" => AutoSave::Off,
            "afterDelay" => AutoSave::AfterDelay,
            // VS Code's "onWindowChange" is the same for a one-window editor.
            "onFocusChange" | "onWindowChange" => AutoSave::OnFocusChange,
            _ => return None,
        })
    }
}

/// `editor.cursorStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CursorStyle {
    #[default]
    Line,
    Block,
    Underline,
    LineThin,
    BlockOutline,
    UnderlineThin,
}

impl CursorStyle {
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "line" => Self::Line,
            "block" => Self::Block,
            "underline" => Self::Underline,
            "line-thin" => Self::LineThin,
            "block-outline" => Self::BlockOutline,
            "underline-thin" => Self::UnderlineThin,
            _ => return None,
        })
    }
}

/// `workbench.reduceMotion`: whether popups appear at once instead of fading in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReduceMotion {
    /// As the system is set.
    #[default]
    Auto,
    On,
    Off,
}

impl ReduceMotion {
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "auto" => Self::Auto,
            "on" => Self::On,
            "off" => Self::Off,
            _ => return None,
        })
    }
}

/// Settings written for one language, as in `"[rust]": { "editor.tabSize": 2 }`. Unset fields use the global value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LangOverrides {
    pub tab_size: Option<usize>,
    pub insert_spaces: Option<bool>,
    pub format_on_save: Option<bool>,
}

/// The coloured letter badges Bracer draws itself.
pub const BUILTIN_ICON_THEME: &str = "Bracer Badges";

/// The Codicons font Bracer ships, which is VS Code's own default.
pub const BUILTIN_PRODUCT_ICON_THEME: &str = "Default";

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub font_size: f32,
    /// `editor.fontFamily`: the code font. Empty picks the best monospace font Windows has.
    pub font_family: String,
    /// `workbench.fontFamily`: the font of menus, tabs, the side bar and dialogs. Empty picks Segoe UI.
    pub ui_font_family: String,
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub auto_closing_brackets: bool,
    pub theme: String,
    /// `workbench.iconTheme`: [`BUILTIN_ICON_THEME`] or the label of an extension's icon theme.
    pub icon_theme: String,
    /// `workbench.productIconTheme`: [`BUILTIN_PRODUCT_ICON_THEME`] or the label of an extension's product icon theme.
    pub product_icon_theme: String,
    /// `diffEditor.renderSideBySide`: show file diffs in two columns instead of one.
    pub diff_side_by_side: bool,
    pub trim_trailing_whitespace: bool,
    /// `files.insertFinalNewline`: end the file with a newline when saving.
    pub insert_final_newline: bool,
    /// `files.trimFinalNewlines`: cut extra newlines at the end of the file when saving.
    pub trim_final_newlines: bool,
    pub format_on_save: bool,
    /// `languageServers` in settings.json: VS Code language id to command and arguments.
    pub language_servers: std::collections::BTreeMap<String, (String, Vec<String>)>,
    /// `editor.minimap.enabled`: the overview strip beside the editor.
    pub minimap: bool,
    /// `editor.wordWrap`: wrap long lines at the editor's width.
    pub word_wrap: bool,
    /// `lsp.autoStart` in settings.json: start the servers for the languages found in the opened folder at launch.
    pub lsp_autostart: bool,
    /// `files.autoSave` and `files.autoSaveDelay` (milliseconds).
    pub auto_save: AutoSave,
    pub auto_save_delay_ms: u64,
    /// `explorer.confirmDragAndDrop`: ask before a dragged file or folder is moved.
    pub confirm_drag_and_drop: bool,
    /// `editor.snippetSuggestions`: list snippets in the completion popup (anything but `"none"`).
    pub snippet_suggestions: bool,
    /// `editor.builtInSnippets`: the snippets that come with Bracer (for every language).
    pub builtin_snippets: bool,
    /// `html.autoClosingTags`: typing `>` or `</` in markup types the closing tag.
    pub auto_closing_tags: bool,
    /// `editor.linkedEditing`: renaming a tag renames its partner.
    pub linked_editing: bool,
    /// `emmet.triggerExpansionOnTab`: Tab expands an Emmet abbreviation.
    pub emmet: bool,
    /// `editor.bracketPairColorization.enabled`: brackets are coloured by how deeply they nest.
    pub bracket_colors: bool,
    /// `editor.stickyScroll.enabled` and `editor.stickyScroll.maxLineCount`: the scopes you are inside stay at the top.
    pub sticky_scroll: bool,
    /// `editor.wordBasedSuggestions`: with no language server, complete from words already in the file.
    pub word_suggestions: bool,
    /// `editor.inlayHints.enabled`: show the language server's hints (types, parameter names) inside lines.
    pub inlay_hints: bool,
    /// `editor.codeLens`: show the language server's lenses (references, run, test) at the end of their lines.
    pub code_lens: bool,
    /// `editor.cursorStyle`: the shape of the caret.
    pub cursor_style: CursorStyle,
    /// `editor.cursorBlinking`: anything but `"solid"` blinks.
    pub cursor_blinks: bool,
    pub reduce_motion: ReduceMotion,
    /// `breadcrumbs.enabled`: the path of the file, and the symbols the caret is in, over the editor.
    pub breadcrumbs: bool,
    /// `editor.formatOnType`: ask the language server to fix up the line after a trigger character (`;`, `}`, newline).
    pub format_on_type: bool,
    /// `editor.rulers`: columns where a thin vertical line is drawn (1-120, at most 8).
    pub rulers: Vec<usize>,
    /// `editor.semanticHighlighting.enabled`: colour code by what the language server says it is.
    pub semantic_highlighting: bool,
    /// `workbench.editor.enablePreview`: a single click in the Explorer opens a replaceable (italic) tab.
    pub enable_preview: bool,
    pub sticky_max_lines: usize,
    /// `"[language]": { ... }` blocks, keyed by VS Code language id (`rust`, `python`, ...).
    pub languages: std::collections::BTreeMap<String, LangOverrides>,
    /// `ai.model` in settings.json: the OpenAI model that writes commit messages.
    pub ai_model: String,
    /// `ai.provider`: who writes them, OpenAI or Gemini (through its OpenAI-compatible endpoint).
    pub ai_provider: crate::ai::Provider,
    /// `ai.geminiModel`: the Gemini model used when the provider is Gemini.
    pub ai_gemini_model: String,
    /// `claude.path`: the `claude` program, when it is not on the PATH. Empty looks for it.
    pub claude_path: String,
    /// `claude.model`: the model the Claude chat asks for (an alias like `sonnet`, or a full name). Empty is the program's own choice.
    pub claude_model: String,
    /// `claude.effort`: how hard Claude thinks: `low`, `medium`, `high`, `xhigh` or `max`. Empty is Claude Code's own choice.
    pub claude_effort: String,
    /// `claude.showThinking`: show Claude's thinking (a summary) in the chat.
    pub claude_show_thinking: bool,
    /// `claude.permissionMode`: what Claude may do without asking: `auto` (the default), `default` (ask before edits), `acceptEdits` or `plan`.
    pub claude_mode: crate::claude::PermissionMode,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_size: 14.0,
            font_family: String::new(),
            ui_font_family: String::new(),
            tab_size: 4,
            insert_spaces: true,
            auto_closing_brackets: true,
            theme: "Bracer Dark".to_owned(),
            icon_theme: BUILTIN_ICON_THEME.to_owned(),
            product_icon_theme: BUILTIN_PRODUCT_ICON_THEME.to_owned(),
            diff_side_by_side: true,
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            trim_final_newlines: false,
            format_on_save: false,
            language_servers: Default::default(),
            minimap: true,
            word_wrap: false,
            lsp_autostart: true,
            auto_save: AutoSave::Off,
            auto_save_delay_ms: 1000,
            confirm_drag_and_drop: true,
            snippet_suggestions: true,
            builtin_snippets: true,
            auto_closing_tags: true,
            linked_editing: true,
            emmet: true,
            bracket_colors: true,
            sticky_scroll: true,
            word_suggestions: true,
            inlay_hints: true,
            code_lens: true,
            cursor_style: CursorStyle::Line,
            cursor_blinks: true,
            reduce_motion: ReduceMotion::Auto,
            breadcrumbs: true,
            format_on_type: false,
            rulers: Vec::new(),
            semantic_highlighting: true,
            enable_preview: true,
            sticky_max_lines: 5,
            languages: Default::default(),
            ai_model: crate::ai::DEFAULT_MODEL.to_owned(),
            ai_provider: crate::ai::Provider::default(),
            claude_path: String::new(),
            claude_model: String::new(),
            claude_effort: String::new(),
            claude_show_thinking: true,
            claude_mode: crate::claude::PermissionMode::default(),
            ai_gemini_model: crate::ai::DEFAULT_GEMINI_MODEL.to_owned(),
        }
    }
}

/// Remove `//` line comments and `/* */` blocks outside strings so VS Code-style
/// "JSON with comments" parses.
pub fn strip_json_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let (mut in_string, mut escaped) = (false, false);
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut prev = ' ';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    if n == '\n' {
                        out.push('\n');
                    }
                    prev = n;
                }
            }
            _ => out.push(c),
        }
    }
    out
}

impl Settings {
    /// Tab size for files of language `id` (a VS Code language id): the language's own setting, else the global one.
    pub fn tab_size_for(&self, id: Option<&str>) -> usize {
        id.and_then(|id| self.languages.get(id)).and_then(|l| l.tab_size).unwrap_or(self.tab_size)
    }

    pub fn insert_spaces_for(&self, id: Option<&str>) -> bool {
        id.and_then(|id| self.languages.get(id)).and_then(|l| l.insert_spaces).unwrap_or(self.insert_spaces)
    }

    pub fn format_on_save_for(&self, id: Option<&str>) -> bool {
        id.and_then(|id| self.languages.get(id)).and_then(|l| l.format_on_save).unwrap_or(self.format_on_save)
    }

    /// The model the chosen provider is asked for.
    pub fn active_ai_model(&self) -> &str {
        match self.ai_provider {
            crate::ai::Provider::OpenAi => &self.ai_model,
            crate::ai::Provider::Gemini => &self.ai_gemini_model,
        }
    }

    /// The settings.json key that holds the chosen provider's model.
    pub fn active_ai_model_key(&self) -> &'static str {
        match self.ai_provider {
            crate::ai::Provider::OpenAi => "ai.model",
            crate::ai::Provider::Gemini => "ai.geminiModel",
        }
    }

    /// Unknown keys, wrong types and out-of-range values fall back to defaults. Invalid
    /// JSON yields all defaults.
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        let Ok(Value::Object(map)) = crate::jsonc::parse(text) else { return s };
        if let Some(v) = map.get("editor.fontSize").and_then(Value::as_f64) {
            s.font_size = (v as f32).clamp(8.0, 40.0);
        }
        if let Some(v) = map.get("editor.tabSize").and_then(Value::as_u64) {
            s.tab_size = (v as usize).clamp(1, 16);
        }
        if let Some(v) = map.get("editor.insertSpaces").and_then(Value::as_bool) {
            s.insert_spaces = v;
        }
        if let Some(v) = map.get("editor.autoClosingBrackets") {
            // VS Code uses strings ("always", "never"); accept those and booleans.
            s.auto_closing_brackets = match v {
                Value::Bool(b) => *b,
                Value::String(m) => m != "never",
                _ => s.auto_closing_brackets,
            };
        }
        if let Some(v) = map.get("workbench.colorTheme").and_then(Value::as_str) {
            s.theme = current_theme_name(v);
        }
        if let Some(v) = map.get("workbench.iconTheme").and_then(Value::as_str) {
            s.icon_theme = current_theme_name(v);
        }
        if let Some(v) = map.get("workbench.productIconTheme").and_then(Value::as_str) {
            s.product_icon_theme = v.to_owned();
        }
        if let Some(v) = map.get("files.autoSave").and_then(Value::as_str).and_then(AutoSave::from_id) {
            s.auto_save = v;
        }
        if let Some(v) = map.get("editor.snippetSuggestions").and_then(Value::as_str) {
            s.snippet_suggestions = v != "none";
        }
        if let Some(v) = map.get("html.autoClosingTags").and_then(Value::as_bool) {
            s.auto_closing_tags = v;
        }
        if let Some(v) = map.get("emmet.triggerExpansionOnTab").and_then(Value::as_bool) {
            s.emmet = v;
        }
        if let Some(v) = map.get("editor.bracketPairColorization.enabled").and_then(Value::as_bool) {
            s.bracket_colors = v;
        }
        if let Some(v) = map.get("editor.wordBasedSuggestions").and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s != "off"))) {
            s.word_suggestions = v;
        }
        if let Some(v) = map.get("editor.stickyScroll.enabled").and_then(Value::as_bool) {
            s.sticky_scroll = v;
        }
        if let Some(v) = map.get("editor.stickyScroll.maxLineCount").and_then(Value::as_u64) {
            s.sticky_max_lines = (v as usize).clamp(1, 10);
        }
        if let Some(v) = map.get("workbench.editor.enablePreview").and_then(Value::as_bool) {
            s.enable_preview = v;
        }
        let on_off = |v: &Value| v.as_bool().or_else(|| v.as_str().map(|s| s != "off" && s != "false"));
        if let Some(v) = map.get("editor.cursorStyle").and_then(Value::as_str).and_then(CursorStyle::from_id) {
            s.cursor_style = v;
        }
        if let Some(v) = map.get("editor.cursorBlinking").and_then(Value::as_str) {
            s.cursor_blinks = v != "solid";
        }
        if let Some(v) = map.get("workbench.reduceMotion").and_then(Value::as_str).and_then(ReduceMotion::from_id) {
            s.reduce_motion = v;
        }
        if let Some(v) = map.get("breadcrumbs.enabled").and_then(Value::as_bool) {
            s.breadcrumbs = v;
        }
        if let Some(v) = map.get("editor.formatOnType").and_then(Value::as_bool) {
            s.format_on_type = v;
        }
        if let Some(v) = map.get("editor.codeLens").and_then(Value::as_bool) {
            s.code_lens = v;
        }
        if let Some(list) = map.get("editor.rulers").and_then(Value::as_array) {
            let mut cols: Vec<usize> = list
                .iter()
                .filter_map(|v| v.as_u64().or_else(|| v.get("column").and_then(Value::as_u64)))
                .filter(|c| (1..=500).contains(c))
                .map(|c| c as usize)
                .collect();
            cols.sort_unstable();
            cols.dedup();
            cols.truncate(8);
            s.rulers = cols;
        }
        if let Some(v) = map.get("editor.inlayHints.enabled").and_then(on_off) {
            s.inlay_hints = v;
        }
        if let Some(v) = map.get("editor.semanticHighlighting.enabled").and_then(on_off) {
            s.semantic_highlighting = v;
        }
        if let Some(v) = map.get("editor.linkedEditing").and_then(Value::as_bool) {
            s.linked_editing = v;
        }
        if let Some(v) = map.get("editor.builtInSnippets").and_then(Value::as_bool) {
            s.builtin_snippets = v;
        }
        if let Some(v) = map.get("editor.fontFamily").and_then(Value::as_str) {
            s.font_family = v.trim().to_owned();
        }
        if let Some(v) = map.get("workbench.fontFamily").and_then(Value::as_str) {
            s.ui_font_family = v.trim().to_owned();
        }
        if let Some(v) = map.get("explorer.confirmDragAndDrop").and_then(Value::as_bool) {
            s.confirm_drag_and_drop = v;
        }
        if let Some(v) = map.get("files.autoSaveDelay").and_then(Value::as_u64) {
            s.auto_save_delay_ms = v.clamp(200, 600_000);
        }
        for (key, value) in &map {
            // "[python]" or "[javascript][typescript]": one block for each language named.
            let Some(inner) = key.strip_prefix('[').and_then(|k| k.strip_suffix(']')) else { continue };
            let Some(block) = value.as_object() else { continue };
            let overrides = LangOverrides {
                tab_size: block.get("editor.tabSize").and_then(Value::as_u64).map(|n| (n as usize).clamp(1, 16)),
                insert_spaces: block.get("editor.insertSpaces").and_then(Value::as_bool),
                format_on_save: block.get("editor.formatOnSave").and_then(Value::as_bool),
            };
            for id in inner.split("][").map(str::trim).filter(|id| !id.is_empty()) {
                s.languages.insert(id.to_owned(), overrides.clone());
            }
        }
        if let Some(v) = map.get("diffEditor.renderSideBySide").and_then(Value::as_bool) {
            s.diff_side_by_side = v;
        }
        if let Some(v) = map.get("files.insertFinalNewline").and_then(Value::as_bool) {
            s.insert_final_newline = v;
        }
        if let Some(v) = map.get("files.trimFinalNewlines").and_then(Value::as_bool) {
            s.trim_final_newlines = v;
        }
        if let Some(v) = map.get("files.trimTrailingWhitespace").and_then(Value::as_bool) {
            s.trim_trailing_whitespace = v;
        }
        if let Some(v) = map.get("editor.formatOnSave").and_then(Value::as_bool) {
            s.format_on_save = v;
        }
        if let Some(v) = map.get("editor.minimap.enabled").and_then(Value::as_bool) {
            s.minimap = v;
        }
        if let Some(v) = map.get("editor.wordWrap") {
            // VS Code writes "on" / "off" (and "wordWrapColumn", "bounded"); booleans are accepted too.
            s.word_wrap = match v {
                Value::Bool(b) => *b,
                Value::String(m) => m != "off",
                _ => s.word_wrap,
            };
        }
        if let Some(v) = map.get("lsp.autoStart").and_then(Value::as_bool) {
            s.lsp_autostart = v;
        }
        if let Some(v) = map.get("ai.model").and_then(Value::as_str).map(str::trim).filter(|m| !m.is_empty()) {
            s.ai_model = v.to_owned();
        }
        if let Some(v) = map.get("ai.geminiModel").and_then(Value::as_str).map(str::trim).filter(|m| !m.is_empty()) {
            s.ai_gemini_model = v.to_owned();
        }
        if let Some(v) = map.get("claude.path").and_then(Value::as_str) {
            s.claude_path = v.trim().to_owned();
        }
        if let Some(v) = map.get("claude.model").and_then(Value::as_str) {
            s.claude_model = v.trim().to_owned();
        }
        if let Some(v) = map.get("claude.effort").and_then(Value::as_str).filter(|v| crate::claude::is_effort(v)) {
            s.claude_effort = v.trim().to_ascii_lowercase();
        }
        if let Some(v) = map.get("claude.showThinking").and_then(Value::as_bool) {
            s.claude_show_thinking = v;
        }
        if let Some(v) = map.get("claude.permissionMode").and_then(Value::as_str).and_then(crate::claude::PermissionMode::from_id) {
            s.claude_mode = v;
        }
        if let Some(v) = map.get("ai.provider").and_then(Value::as_str).and_then(crate::ai::Provider::from_id) {
            s.ai_provider = v;
        }
        if let Some(servers) = map.get("languageServers").and_then(Value::as_object) {
            for (id, entry) in servers {
                let Some(command) = entry.get("command").and_then(Value::as_str).filter(|c| !c.is_empty()) else { continue };
                let args = entry.get("args").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                s.language_servers.insert(id.clone(), (command.to_owned(), args));
            }
        }
        s
    }

    /// Text for a freshly created `settings.json`.
    pub fn template() -> String {
        let d = Self::default();
        format!(
            "{{\n    // Editor font size in pixels (8-40)\n    \"editor.fontSize\": {},\n    \"editor.tabSize\": {},\n    \"editor.insertSpaces\": {},\n    \"editor.autoClosingBrackets\": \"always\",\n    // One of: Bracer Dark, Bracer Light, Bracer High Contrast\n    \"workbench.colorTheme\": \"{}\",\n    \"files.trimTrailingWhitespace\": {},\n    \"editor.formatOnSave\": {}\n}}\n",
            d.font_size, d.tab_size, d.insert_spaces, d.theme, d.trim_trailing_whitespace, d.format_on_save
        )
    }
}

/// `text` (the contents of settings.json) with `key` set to `json_value` (already valid JSON).
///
/// Edits in place so comments, ordering and every other key survive: an existing `"key": value`
/// has just its value replaced, and a new key is added before the final `}`. Only when the file
/// cannot be edited safely this way (a trailing line comment on the last entry) is it rewritten
/// from its parsed content, which drops comments.
pub fn set_value(text: &str, key: &str, json_value: &str) -> String {
    let needle = format!("\"{key}\"");
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("//") {
            if let Some(at) = line.find(&needle) {
                let after = &line[at + needle.len()..];
                let colon = after.trim_start();
                if let Some(rest) = colon.strip_prefix(':') {
                    let value_start = offset + at + needle.len() + (after.len() - colon.len()) + 1 + (rest.len() - rest.trim_start().len());
                    let value_end = offset + at + needle.len() + (after.len() - colon.len()) + 1 + value_length(rest);
                    return format!("{}{}{}", &text[..value_start], json_value, &text[value_end..]);
                }
            }
        }
        offset += line.len();
    }
    let Some(close) = text.rfind('}') else {
        return format!("{{\n    {needle}: {json_value}\n}}\n");
    };
    let before = text[..close].trim_end();
    let last_line = before.rsplit('\n').next().unwrap_or("");
    if last_line.contains("//") {
        let mut map = match crate::jsonc::parse(text) {
            Ok(Value::Object(map)) => map,
            _ => serde_json::Map::new(),
        };
        map.insert(key.to_owned(), serde_json::from_str(json_value).unwrap_or(Value::Null));
        return serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default() + "\n";
    }
    let comma = if before.ends_with('{') || before.ends_with(',') { "" } else { "," };
    format!("{before}{comma}\n    {needle}: {json_value}\n{}", &text[close..])
}

/// Byte length of the JSON value at the start of `rest` (after the colon): a string, or a bare
/// number/boolean/null up to the next `,`, `}` or line end.
fn value_length(rest: &str) -> usize {
    let lead = rest.len() - rest.trim_start().len();
    let body = &rest[lead..];
    if let Some(inner) = body.strip_prefix('"') {
        let mut escaped = false;
        for (i, c) in inner.char_indices() {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => return lead + i + 2,
                _ => escaped = false,
            }
        }
        return rest.len();
    }
    let end = body.find([',', '}', '\n', '/']).unwrap_or(body.len());
    lead + body[..end].trim_end().len()
}

/// The built-in themes were called "Forge ..." up to 0.2.0, and settings from then still say so.
fn current_theme_name(name: &str) -> String {
    match name {
        "Forge Dark" | "Forge Light" | "Forge High Contrast" | "Forge Badges" => name.replacen("Forge", "Bracer", 1),
        _ => name.to_owned(),
    }
}

/// Where user configuration lives: `%APPDATA%\Forge` on Windows, `~/.config/forge` elsewhere
/// (or `FORGE_CONFIG_DIR`).
pub fn config_dir() -> PathBuf {
    // `FORGE_CONFIG_DIR` relocates everything (tests, portable installs).
    if let Some(dir) = std::env::var_os("FORGE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.unwrap_or_else(std::env::temp_dir).join(if cfg!(windows) { "Forge" } else { "forge" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_names_from_before_the_rename_still_work() {
        let s = Settings::parse(r#"{ "workbench.colorTheme": "Forge Light", "workbench.iconTheme": "Forge Badges" }"#);
        assert_eq!((s.theme.as_str(), s.icon_theme.as_str()), ("Bracer Light", BUILTIN_ICON_THEME));
        assert_eq!(Settings::parse(r#"{ "workbench.colorTheme": "Forge of Empires" }"#).theme, "Forge of Empires");
    }

    #[test]
    fn caret_motion_and_breadcrumb_settings_are_read() {
        let d = Settings::default();
        assert!(d.cursor_blinks && d.breadcrumbs && d.reduce_motion == ReduceMotion::Auto);
        let s = Settings::parse(r#"{ "editor.cursorBlinking": "solid", "workbench.reduceMotion": "on", "breadcrumbs.enabled": false }"#);
        assert!(!s.cursor_blinks && !s.breadcrumbs && s.reduce_motion == ReduceMotion::On);
        assert!(Settings::parse(r#"{ "editor.cursorBlinking": "smooth", "workbench.reduceMotion": "maybe" }"#) == d);
    }

    #[test]
    fn auto_save_and_per_language_blocks_are_read() {
        let s = Settings::parse(
            r#"{
            "editor.tabSize": 4, "editor.insertSpaces": true, "editor.formatOnSave": false,
            "files.autoSave": "afterDelay", "files.autoSaveDelay": 50,
            "[rust]": { "editor.tabSize": 2, "editor.formatOnSave": true },
            "[javascript][typescript]": { "editor.insertSpaces": false, "editor.tabSize": 99 },
            "[bad]": 7
        }"#,
        );
        assert_eq!((s.auto_save, s.auto_save_delay_ms), (AutoSave::AfterDelay, 200));
        assert_eq!(s.tab_size_for(Some("rust")), 2);
        assert!(s.format_on_save_for(Some("rust")) && !s.format_on_save_for(Some("python")));
        assert!(s.insert_spaces_for(Some("rust")));
        assert!(!s.insert_spaces_for(Some("typescript")) && !s.insert_spaces_for(Some("javascript")));
        assert_eq!(s.tab_size_for(Some("typescript")), 16);
        assert_eq!(s.tab_size_for(None), 4);
        assert_eq!(Settings::parse(r#"{ "files.autoSave": "onWindowChange" }"#).auto_save, AutoSave::OnFocusChange);
        assert_eq!(Settings::parse(r#"{ "files.autoSave": "nonsense" }"#).auto_save, AutoSave::Off);
        let f = Settings::parse(r#"{ "files.insertFinalNewline": true, "files.trimFinalNewlines": true }"#);
        assert!(f.insert_final_newline && f.trim_final_newlines);
        let r = Settings::parse(r#"{ "editor.rulers": [100, 80, 80, 0, { "column": 120 }, "x", 9999], "editor.codeLens": false }"#);
        assert_eq!(r.rulers, vec![80, 100, 120]);
        assert_eq!(Settings::parse(r#"{ "editor.cursorStyle": "block-outline", "editor.formatOnType": true }"#).cursor_style, CursorStyle::BlockOutline);
        assert_eq!(Settings::parse(r#"{ "editor.cursorStyle": "wide" }"#).cursor_style, CursorStyle::Line);
        assert!(Settings::parse(r#"{ "editor.formatOnType": true }"#).format_on_type && !Settings::default().format_on_type);
        assert!(!r.code_lens && Settings::default().code_lens && Settings::default().rulers.is_empty());
        assert!(!Settings::default().insert_final_newline);
        assert!(Settings::default().confirm_drag_and_drop);
        assert!(Settings::default().snippet_suggestions && Settings::default().builtin_snippets);
        assert!(!Settings::parse(r#"{ "editor.builtInSnippets": false }"#).builtin_snippets);
        assert!(Settings::default().auto_closing_tags && Settings::default().linked_editing);
        let off = Settings::parse(r#"{ "html.autoClosingTags": false, "editor.linkedEditing": false }"#);
        assert!(!off.auto_closing_tags && !off.linked_editing);
        assert!(Settings::default().enable_preview);
        assert!(Settings::default().inlay_hints && Settings::default().semantic_highlighting);
        let off = Settings::parse(r#"{ "editor.inlayHints.enabled": "off", "editor.semanticHighlighting.enabled": false }"#);
        assert!(!off.inlay_hints && !off.semantic_highlighting);
        assert!(!Settings::parse(r#"{ "workbench.editor.enablePreview": false }"#).enable_preview);
        let claude = Settings::parse(r#"{ "claude.path": " /opt/claude ", "claude.model": "sonnet", "claude.permissionMode": "acceptEdits", "claude.effort": "High" }"#);
        assert_eq!(claude.claude_effort, "high");
        assert_eq!(Settings::parse(r#"{ "claude.effort": "extreme" }"#).claude_effort, "");
        assert!(Settings::default().claude_show_thinking && !Settings::parse(r#"{ "claude.showThinking": false }"#).claude_show_thinking);
        assert_eq!((claude.claude_path.as_str(), claude.claude_model.as_str(), claude.claude_mode), ("/opt/claude", "sonnet", crate::claude::PermissionMode::AcceptEdits));
        assert_eq!(Settings::parse(r#"{ "claude.permissionMode": "bogus" }"#).claude_mode, crate::claude::PermissionMode::Auto);
        assert!(!Settings::parse(r#"{ "editor.snippetSuggestions": "none" }"#).snippet_suggestions);
        assert!(Settings::parse(r#"{ "editor.snippetSuggestions": "top" }"#).snippet_suggestions);
        let f = Settings::parse(r#"{ "editor.fontFamily": " JetBrains Mono ", "workbench.fontFamily": "Inter" }"#);
        assert_eq!((f.font_family.as_str(), f.ui_font_family.as_str()), ("JetBrains Mono", "Inter"));
        assert!(!Settings::parse(r#"{ "explorer.confirmDragAndDrop": false }"#).confirm_drag_and_drop);
    }

    #[test]
    fn parses_known_keys_with_comments_and_clamps() {
        let text = r#"{
            // font
            "editor.fontSize": 99, /* too big */
            "editor.tabSize": 2,
            "editor.insertSpaces": false,
            "editor.autoClosingBrackets": "never",
            "workbench.colorTheme": "Bracer Light",
            "files.trimTrailingWhitespace": true,
            "url": "http://not-a-comment.example", "unknown": 1
        }"#;
        let s = Settings::parse(text);
        assert_eq!(s.font_size, 40.0);
        assert_eq!(s.tab_size, 2);
        assert!(!s.insert_spaces && !s.auto_closing_brackets && s.trim_trailing_whitespace);
        assert_eq!(s.theme, "Bracer Light");
    }

    #[test]
    fn invalid_or_wrongly_typed_input_keeps_defaults() {
        assert_eq!(Settings::parse("{ not json"), Settings::default());
        // Trailing commas are fine in VS Code settings files.
        assert_eq!(Settings::parse(r#"{ "editor.tabSize": 2, }"#).tab_size, 2);
        assert_eq!(Settings::parse("[1,2]"), Settings::default());
        let s = Settings::parse(r#"{ "editor.tabSize": "four", "editor.fontSize": null }"#);
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn language_server_overrides_parse_and_skip_entries_without_a_command() {
        let s = Settings::parse(r#"{ "languageServers": {
            "python": { "command": "pylsp", "args": ["-v"] },
            "go": { "command": "gopls" },
            "lua": { "args": ["x"] },
            "ruby": "solargraph"
        } }"#);
        assert_eq!(s.language_servers.len(), 2);
        assert_eq!(s.language_servers["python"], ("pylsp".to_owned(), vec!["-v".to_owned()]));
        assert_eq!(s.language_servers["go"], ("gopls".to_owned(), vec![]));
    }

    #[test]
    fn the_template_parses_back_to_the_defaults() {
        assert_eq!(Settings::parse(&Settings::template()), Settings::default());
    }

    #[test]
    fn comment_stripping_leaves_strings_alone() {
        assert_eq!(strip_json_comments(r#"{"a": "x//y" // c
}"#), "{\"a\": \"x//y\" \n}");
        assert_eq!(strip_json_comments(r#""q\"//still string""#), r#""q\"//still string""#);
    }

    #[test]
    fn set_value_replaces_in_place_and_keeps_comments() {
        let text = "{\n    // size in pixels\n    \"editor.fontSize\": 14, // keep\n    \"workbench.colorTheme\": \"Bracer Dark\",\n    \"editor.insertSpaces\": true\n}\n";
        let out = set_value(text, "editor.fontSize", "18");
        assert_eq!(out, "{\n    // size in pixels\n    \"editor.fontSize\": 18, // keep\n    \"workbench.colorTheme\": \"Bracer Dark\",\n    \"editor.insertSpaces\": true\n}\n");
        let out = set_value(&out, "workbench.colorTheme", "\"Bracer Light\"");
        assert!(out.contains("\"workbench.colorTheme\": \"Bracer Light\","), "{out}");
        let out = set_value(&out, "editor.insertSpaces", "false");
        assert!(out.contains("\"editor.insertSpaces\": false\n}"), "{out}");
        assert_eq!(Settings::parse(&out).font_size, 18.0);
        assert!(!Settings::parse(&out).insert_spaces);
    }

    #[test]
    fn set_value_ignores_commented_out_keys_and_adds_new_ones() {
        let text = "{\n    // \"editor.tabSize\": 8,\n    \"editor.fontSize\": 14\n}\n";
        let out = set_value(text, "editor.tabSize", "2");
        assert!(out.contains("// \"editor.tabSize\": 8,"), "the comment is untouched: {out}");
        assert!(out.contains("\"editor.fontSize\": 14,\n    \"editor.tabSize\": 2\n}"), "{out}");
        assert_eq!(Settings::parse(&out).tab_size, 2);
        let empty = set_value("{}", "ai.model", "\"gpt-5-nano\"");
        assert_eq!(empty, "{\n    \"ai.model\": \"gpt-5-nano\"\n}");
        assert_eq!(Settings::parse(&set_value("", "ai.model", "\"x\"")).ai_model, "x");
    }

    #[test]
    fn set_value_falls_back_to_a_rewrite_when_the_last_entry_has_a_comment() {
        let out = set_value("{\n    \"editor.fontSize\": 14 // last\n}\n", "editor.tabSize", "2");
        let parsed = Settings::parse(&out);
        assert_eq!((parsed.font_size, parsed.tab_size), (14.0, 2), "{out}");
    }
}
