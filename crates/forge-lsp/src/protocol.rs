//! Typed views of the LSP messages Bracer uses, parsed leniently from JSON.
//!
//! Servers vary in which optional fields they send, so every parser here tolerates
//! missing fields and skips malformed entries instead of failing the whole message.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use url::Url;

/// A position in LSP terms: zero-based line, UTF-16 code unit column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub character: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

impl Range {
    /// Whether `at` is in it or at one of its ends.
    pub fn touches(&self, at: Position) -> bool {
        self.start <= at && at <= self.end
    }

    /// Where the text of this range is once `replaced` has become `inserted`. A line added right before it moves it along.
    pub fn after_edit(self, replaced: Range, inserted: &str) -> Range {
        let key = |p: Position| (p.line, p.character);
        let last = inserted.rsplit('\n').next().unwrap_or("").encode_utf16().count();
        let added = inserted.matches('\n').count();
        let end = Position { line: replaced.start.line + added, character: if added == 0 { replaced.start.character + last } else { last } };
        let moved = |p: Position| {
            if key(p) < key(replaced.start) {
                p
            } else if key(p) < key(replaced.end) {
                replaced.start
            } else if p.line == replaced.end.line {
                Position { line: end.line, character: end.character + p.character - replaced.end.character }
            } else {
                Position { line: p.line + end.line - replaced.end.line, character: p.character }
            }
        };
        // What is typed right after it is not part of it.
        let stays = key(self.end) == key(replaced.start) && key(self.start) < key(self.end);
        Range { start: moved(self.start), end: if stays { self.end } else { moved(self.end) } }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub range: Range,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEditSpec {
    pub range: Range,
    pub new_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub detail: Option<String>,
    pub kind: Option<u32>,
    pub sort_text: Option<String>,
    /// Edit to apply when accepted; takes priority over `insert_text`.
    pub edit: Option<TextEditSpec>,
    pub insert_text: Option<String>,
}

/// One change of a `textDocument/didChange` notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentChange {
    pub range: Range,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgressKind {
    Begin,
    Report,
    End,
}

/// A `$/progress` work-done update, e.g. rust-analyzer indexing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub token: String,
    pub kind: ProgressKind,
    pub title: Option<String>,
    pub message: Option<String>,
}

pub fn path_to_uri(path: &Path) -> Option<String> {
    Url::from_file_path(path).ok().map(String::from)
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri).ok()?.to_file_path().ok()
}

fn position(value: &Value) -> Option<Position> {
    Some(Position {
        line: value.get("line")?.as_u64()? as usize,
        character: value.get("character")?.as_u64()? as usize,
    })
}

fn range(value: &Value) -> Option<Range> {
    Some(Range { start: position(value.get("start")?)?, end: position(value.get("end")?)? })
}

fn range_json(r: Range) -> Value {
    json!({
        "start": { "line": r.start.line, "character": r.start.character },
        "end": { "line": r.end.line, "character": r.end.character },
    })
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

/// `textDocument/publishDiagnostics` params. `None` when the URI is not a file URI.
pub fn parse_diagnostics(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let path = uri_to_path(params.get("uri")?.as_str()?)?;
    let diagnostics = params
        .get("diagnostics")?
        .as_array()?
        .iter()
        .filter_map(|d| {
            let severity = match d.get("severity").and_then(Value::as_u64) {
                Some(2) => Severity::Warning,
                Some(3) => Severity::Information,
                Some(4) => Severity::Hint,
                // Severity is optional; servers leave the interpretation to the client.
                _ => Severity::Error,
            };
            Some(Diagnostic {
                range: range(d.get("range")?)?,
                severity,
                message: string_field(d, "message")?,
                source: string_field(d, "source"),
            })
        })
        .collect();
    Some((path, diagnostics))
}

/// `textDocument/completion` result: a bare array or a `CompletionList`.
pub fn parse_completion(result: &Value) -> Vec<CompletionItem> {
    let items = result.get("items").unwrap_or(result);
    let Some(items) = items.as_array() else { return Vec::new() };
    let mut parsed: Vec<CompletionItem> = items
        .iter()
        .filter_map(|item| {
            let edit = item.get("textEdit").and_then(|edit| {
                // InsertReplaceEdit carries `insert` and `replace` ranges; use `insert`.
                let r = edit.get("range").or_else(|| edit.get("insert"))?;
                Some(TextEditSpec { range: range(r)?, new_text: string_field(edit, "newText")? })
            });
            Some(CompletionItem {
                label: string_field(item, "label")?,
                detail: string_field(item, "detail"),
                kind: item.get("kind").and_then(Value::as_u64).map(|k| k as u32),
                sort_text: string_field(item, "sortText"),
                edit,
                insert_text: string_field(item, "insertText"),
            })
        })
        .collect();
    parsed.sort_by(|a, b| {
        a.sort_text.as_deref().unwrap_or(&a.label).cmp(b.sort_text.as_deref().unwrap_or(&b.label))
    });
    parsed
}

/// `textDocument/definition` result: `Location`, `Location[]` or `LocationLink[]`.
pub fn parse_locations(result: &Value) -> Vec<Location> {
    let one = |value: &Value| -> Option<Location> {
        let (uri, r) = match value.get("targetUri") {
            Some(uri) => (uri, value.get("targetSelectionRange").or_else(|| value.get("targetRange"))?),
            None => (value.get("uri")?, value.get("range")?),
        };
        Some(Location { path: uri_to_path(uri.as_str()?)?, range: range(r)? })
    };
    match result {
        Value::Array(all) => all.iter().filter_map(one).collect(),
        Value::Object(_) => one(result).into_iter().collect(),
        _ => Vec::new(),
    }
}

pub fn parse_progress(params: &Value) -> Option<Progress> {
    let token = match params.get("token")? {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let value = params.get("value")?;
    let kind = match value.get("kind")?.as_str()? {
        "begin" => ProgressKind::Begin,
        "report" => ProgressKind::Report,
        "end" => ProgressKind::End,
        _ => return None,
    };
    Some(Progress { token, kind, title: string_field(value, "title"), message: string_field(value, "message") })
}

/// The reply to a request a server sends to the client. Servers block on these, so
/// unknown methods get a null result rather than silence.
pub fn answer_server_request(method: &str, params: &Value) -> Value {
    match method {
        // One setting object per requested item. Empty, like an editor with nothing configured:
        // some servers (CSS) fail to validate when given null instead of an object.
        "workspace/configuration" => {
            let count = params.get("items").and_then(Value::as_array).map_or(0, Vec::len);
            Value::Array(vec![json!({}); count])
        }
        // Bracer applies edits from its own requests; it declines ones a server pushes.
        "workspace/applyEdit" => json!({ "applied": false }),
        _ => Value::Null,
    }
}

/// A symbol from `textDocument/documentSymbol`, flattened with its nesting depth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: u32,
    pub range: Range,
    pub depth: usize,
    /// The last line of all of it, where `range` is only its name.
    pub end: usize,
}

impl Symbol {
    /// Short label for a symbol kind, as shown in the outline.
    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            2..=4 => "mod",
            5 => "class",
            6 | 12 => "fn",
            7 | 8 => "field",
            9 | 10 => "enum",
            11 => "trait",
            13 | 14 => "const",
            22 => "variant",
            23 => "struct",
            _ => "sym",
        }
    }
}

/// A file's worth of edits from a `WorkspaceEdit`.
pub type FileEdits = (PathBuf, Vec<TextEditSpec>);

#[derive(Clone, Debug, PartialEq)]
pub struct CodeAction {
    pub title: String,
    pub kind: Option<String>,
    pub preferred: bool,
    pub edit: Vec<FileEdits>,
    /// A server-side command to run; Bracer applies `edit` but cannot run commands.
    pub command: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureHelp {
    pub label: String,
    /// Char range of the active parameter within `label`.
    pub active: Option<(usize, usize)>,
    pub documentation: Option<String>,
}

fn markup_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("value").and_then(Value::as_str).map(str::to_owned),
        _ => None,
    }
}

/// `textDocument/hover` result as Markdown: code, which has a language, and plain text go in fences.
pub fn parse_hover(result: &Value) -> Option<String> {
    let part = |value: &Value| -> Option<String> {
        let text = markup_text(value)?;
        if text.trim().is_empty() {
            return None;
        }
        let language = match value.get("language").and_then(Value::as_str) {
            Some(language) => language,
            None if value.get("kind").and_then(Value::as_str) == Some("plaintext") => "",
            None => return Some(text.trim().to_owned()),
        };
        // The fence is longer than any in the text.
        let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let fence = "`".repeat(longest.max(2) + 1);
        Some(format!("{fence}{language}\n{}\n{fence}", text.trim_matches('\n')))
    };
    let text = match result.get("contents")? {
        Value::Array(parts) => parts.iter().filter_map(part).collect::<Vec<_>>().join("\n\n"),
        other => part(other)?,
    };
    (!text.is_empty()).then_some(text)
}

pub fn parse_signature_help(result: &Value) -> Option<SignatureHelp> {
    let signatures = result.get("signatures")?.as_array()?;
    let which = result.get("activeSignature").and_then(Value::as_u64).unwrap_or(0) as usize;
    let sig = signatures.get(which).or_else(|| signatures.first())?;
    let label = string_field(sig, "label")?;
    let active_index = sig.get("activeParameter").or_else(|| result.get("activeParameter")).and_then(Value::as_u64);
    let active = active_index.and_then(|i| {
        let param = sig.get("parameters")?.as_array()?.get(i as usize)?;
        match param.get("label")? {
            Value::String(text) => label.find(text.as_str()).map(|byte| {
                let start = label[..byte].chars().count();
                (start, start + text.chars().count())
            }),
            Value::Array(pair) => Some((pair.first()?.as_u64()? as usize, pair.get(1)?.as_u64()? as usize)),
            _ => None,
        }
    });
    Some(SignatureHelp { label, active, documentation: sig.get("documentation").and_then(markup_text) })
}

pub fn parse_text_edits(value: &Value) -> Vec<TextEditSpec> {
    let Some(edits) = value.as_array() else { return Vec::new() };
    edits
        .iter()
        .filter_map(|e| Some(TextEditSpec { range: range(e.get("range")?)?, new_text: string_field(e, "newText")? }))
        .collect()
}

/// A `WorkspaceEdit`: both the `changes` map and `documentChanges` forms. File
/// create/rename/delete operations are skipped.
pub fn parse_workspace_edit(edit: &Value) -> Vec<FileEdits> {
    let mut out: Vec<FileEdits> = Vec::new();
    if let Some(changes) = edit.get("changes").and_then(Value::as_object) {
        for (uri, edits) in changes {
            if let Some(path) = uri_to_path(uri) {
                out.push((path, parse_text_edits(edits)));
            }
        }
    }
    if let Some(changes) = edit.get("documentChanges").and_then(Value::as_array) {
        for change in changes {
            let uri = change.get("textDocument").and_then(|t| t.get("uri")).and_then(Value::as_str);
            let (Some(uri), Some(edits)) = (uri, change.get("edits")) else { continue };
            if let Some(path) = uri_to_path(uri) {
                out.push((path, parse_text_edits(edits)));
            }
        }
    }
    out
}

/// An entry of a call or type hierarchy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HierarchyItem {
    pub name: String,
    pub detail: Option<String>,
    pub kind: u32,
    pub location: Location,
    /// The item as the server sent it, to ask for what is around it in turn.
    pub raw: Value,
}

impl HierarchyItem {
    pub fn kind_label(&self) -> &'static str {
        Symbol { name: String::new(), kind: self.kind, range: self.location.range, depth: 0, end: 0 }.kind_label()
    }
}

/// `callHierarchy/incomingCalls` (`{ from }`), `outgoingCalls` (`{ to }`) and `typeHierarchy/supertypes` / `subtypes`
/// (plain items) answers, or the items of a `prepare...Hierarchy` answer.
pub fn parse_hierarchy_items(result: &Value) -> Vec<HierarchyItem> {
    let Some(entries) = result.as_array() else { return Vec::new() };
    entries
        .iter()
        .filter_map(|e| {
            let item = e.get("from").or_else(|| e.get("to")).unwrap_or(e);
            let name = string_field(item, "name")?;
            let uri = uri_to_path(item.get("uri")?.as_str()?)?;
            let r = item.get("selectionRange").or_else(|| item.get("range")).and_then(range)?;
            Some(HierarchyItem { name, detail: string_field(item, "detail").filter(|d| !d.is_empty()), kind: item.get("kind").and_then(Value::as_u64).unwrap_or(0) as u32, location: Location { path: uri, range: r }, raw: item.clone() })
        })
        .collect()
}

/// One answer of `workspace/symbol`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: u32,
    /// The enclosing type or module, when the server says.
    pub container: Option<String>,
    pub location: Location,
}

impl WorkspaceSymbol {
    pub fn kind_label(&self) -> &'static str {
        Symbol { name: String::new(), kind: self.kind, range: self.location.range, depth: 0, end: 0 }.kind_label()
    }
}

/// `workspace/symbol`: `SymbolInformation[]` or `WorkspaceSymbol[]` (whose location may have no range).
pub fn parse_workspace_symbols(result: &Value) -> Vec<WorkspaceSymbol> {
    let Some(items) = result.as_array() else { return Vec::new() };
    items
        .iter()
        .filter_map(|item| {
            let name = string_field(item, "name")?;
            let kind = item.get("kind").and_then(Value::as_u64)? as u32;
            let loc = item.get("location")?;
            let path = uri_to_path(loc.get("uri")?.as_str()?)?;
            let r = loc.get("range").and_then(range).unwrap_or(Range { start: Position { line: 0, character: 0 }, end: Position { line: 0, character: 0 } });
            Some(WorkspaceSymbol { name, kind, container: string_field(item, "containerName").filter(|c| !c.is_empty()), location: Location { path, range: r } })
        })
        .collect()
}

/// `textDocument/documentSymbol`: hierarchical `DocumentSymbol[]` or flat `SymbolInformation[]`.
pub fn parse_document_symbols(result: &Value) -> Vec<Symbol> {
    fn walk(items: &[Value], depth: usize, out: &mut Vec<Symbol>) {
        for item in items {
            let (Some(name), Some(kind)) = (string_field(item, "name"), item.get("kind").and_then(Value::as_u64)) else { continue };
            let r = item
                .get("selectionRange")
                .or_else(|| item.get("range"))
                .or_else(|| item.get("location").and_then(|l| l.get("range")))
                .and_then(range);
            let Some(r) = r else { continue };
            let end = item.get("range").and_then(range).unwrap_or(r).end.line;
            out.push(Symbol { name, kind: kind as u32, range: r, depth, end });
            if let Some(children) = item.get("children").and_then(Value::as_array) {
                walk(children, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(items) = result.as_array() {
        walk(items, 0, &mut out);
    }
    out
}

/// One token of `textDocument/semanticTokens/full`: where it is (UTF-16 units), what it is and its modifiers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticToken {
    pub line: usize,
    pub start: usize,
    pub length: usize,
    /// The token type's name from the server's legend (`function`, `variable`, ...).
    pub kind: String,
    /// Bit set over the legend's modifiers.
    pub modifiers: u32,
}

/// The token type names of a server's `semanticTokensProvider.legend`, from its `initialize` result.
pub fn semantic_legend(initialize_result: &Value) -> Option<Vec<String>> {
    let legend = initialize_result.get("capabilities")?.get("semanticTokensProvider")?.get("legend")?;
    let types = legend.get("tokenTypes")?.as_array()?;
    Some(types.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
}

/// Whether a server offers `textDocument/semanticTokens/full`.
pub fn supports_full_semantic_tokens(initialize_result: &Value) -> bool {
    let Some(provider) = initialize_result.get("capabilities").and_then(|c| c.get("semanticTokensProvider")) else { return false };
    match provider.get("full") {
        Some(Value::Bool(b)) => *b,
        Some(Value::Object(_)) => true,
        _ => false,
    }
}

/// The characters after which a server wants `textDocument/onTypeFormatting`.
pub fn on_type_triggers(initialize_result: &Value) -> Vec<String> {
    let Some(p) = initialize_result.get("capabilities").and_then(|c| c.get("documentOnTypeFormattingProvider")) else { return Vec::new() };
    let first = p.get("firstTriggerCharacter").and_then(Value::as_str).map(str::to_owned);
    let more = p.get("moreTriggerCharacter").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.as_str().map(str::to_owned));
    first.into_iter().chain(more).collect()
}

pub fn on_type_formatting_params(uri: &str, at: Position, ch: &str, tab_size: usize, insert_spaces: bool) -> Value {
    json!({ "textDocument": { "uri": uri }, "position": { "line": at.line, "character": at.character }, "ch": ch, "options": { "tabSize": tab_size, "insertSpaces": insert_spaces } })
}

/// Whether a server offers `textDocument/codeLens`.
pub fn supports_code_lens(initialize_result: &Value) -> bool {
    matches!(initialize_result.get("capabilities").and_then(|c| c.get("codeLensProvider")), Some(Value::Bool(true) | Value::Object(_)))
}

/// A code lens: the line it sits on and its title, when the server already gave the command (else it must be resolved).
#[derive(Clone, Debug, PartialEq)]
pub struct CodeLens {
    pub line: usize,
    pub title: Option<String>,
    /// The lens as the server sent it, for `codeLens/resolve`.
    pub raw: Value,
}

pub fn parse_code_lenses(result: &Value) -> Vec<CodeLens> {
    let Some(items) = result.as_array() else { return Vec::new() };
    items
        .iter()
        .filter_map(|item| {
            let line = item.get("range")?.get("start")?.get("line")?.as_u64()? as usize;
            Some(CodeLens { line, title: lens_title(item), raw: item.clone() })
        })
        .collect()
}

/// The title of a (resolved) lens.
pub fn lens_title(lens: &Value) -> Option<String> {
    lens.get("command")?.get("title")?.as_str().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

pub fn supports_inlay_hints(initialize_result: &Value) -> bool {
    match initialize_result.get("capabilities").and_then(|c| c.get("inlayHintProvider")) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Object(_)) => true,
        _ => false,
    }
}

/// Decode the relative `data` array of a semantic tokens reply into absolute tokens.
pub fn parse_semantic_tokens(result: &Value, legend: &[String]) -> Vec<SemanticToken> {
    let Some(data) = result.get("data").and_then(Value::as_array) else { return Vec::new() };
    let numbers: Vec<u64> = data.iter().filter_map(Value::as_u64).collect();
    let (mut line, mut start) = (0usize, 0usize);
    let mut out = Vec::with_capacity(numbers.len() / 5);
    for chunk in numbers.chunks_exact(5) {
        let (delta_line, delta_start, length, kind, modifiers) = (chunk[0] as usize, chunk[1] as usize, chunk[2] as usize, chunk[3] as usize, chunk[4] as u32);
        line += delta_line;
        start = if delta_line == 0 { start + delta_start } else { delta_start };
        if let Some(kind) = legend.get(kind) {
            out.push(SemanticToken { line, start, length, kind: kind.clone(), modifiers });
        }
    }
    out
}

/// One inlay hint: text a server wants shown inside a line without being part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlayHint {
    pub line: usize,
    /// UTF-16 column the hint sits before.
    pub character: usize,
    /// The label, with its padding already added as spaces.
    pub label: String,
    /// 1 for a type, 2 for a parameter name.
    pub kind: u8,
}

/// `textDocument/inlayHint` params for the whole file; `end` is the `(line, UTF-16 column)` where the text ends.
pub fn inlay_hint_params(uri: &str, end: (usize, usize)) -> Value {
    json!({ "textDocument": { "uri": uri }, "range": { "start": { "line": 0, "character": 0 }, "end": { "line": end.0, "character": end.1 } } })
}

pub fn parse_inlay_hints(result: &Value) -> Vec<InlayHint> {
    let Some(items) = result.as_array() else { return Vec::new() };
    let mut hints: Vec<InlayHint> = items
        .iter()
        .filter_map(|item| {
            let position = item.get("position")?;
            let label = match item.get("label")? {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts.iter().filter_map(|p| p.get("value").and_then(Value::as_str)).collect::<String>(),
                _ => return None,
            };
            if label.is_empty() || label.contains('\n') {
                return None;
            }
            let left = if item.get("paddingLeft").and_then(Value::as_bool).unwrap_or(false) { " " } else { "" };
            let right = if item.get("paddingRight").and_then(Value::as_bool).unwrap_or(false) { " " } else { "" };
            Some(InlayHint {
                line: position.get("line")?.as_u64()? as usize,
                character: position.get("character")?.as_u64()? as usize,
                label: format!("{left}{label}{right}"),
                kind: item.get("kind").and_then(Value::as_u64).unwrap_or(0) as u8,
            })
        })
        .collect();
    hints.sort_by_key(|h| (h.line, h.character));
    hints
}

pub fn parse_code_actions(result: &Value) -> Vec<CodeAction> {
    let Some(items) = result.as_array() else { return Vec::new() };
    items
        .iter()
        .filter_map(|item| {
            let title = string_field(item, "title")?;
            // A bare `Command` has a string `command`; a CodeAction nests it.
            let command = match item.get("command") {
                Some(Value::String(c)) => Some(c.clone()),
                Some(obj) => string_field(obj, "command"),
                None => None,
            };
            Some(CodeAction {
                title,
                kind: string_field(item, "kind"),
                preferred: item.get("isPreferred").and_then(Value::as_bool).unwrap_or(false),
                edit: item.get("edit").map(parse_workspace_edit).unwrap_or_default(),
                command,
            })
        })
        .collect()
}

pub fn diagnostic_json(d: &Diagnostic) -> Value {
    let severity = match d.severity {
        Severity::Error => 1,
        Severity::Warning => 2,
        Severity::Information => 3,
        Severity::Hint => 4,
    };
    json!({ "range": range_json(d.range), "severity": severity, "message": d.message, "source": d.source })
}

pub fn rename_params(uri: &str, at: Position, new_name: &str) -> Value {
    let mut params = text_document_position(uri, at);
    params["newName"] = json!(new_name);
    params
}

pub fn references_params(uri: &str, at: Position) -> Value {
    let mut params = text_document_position(uri, at);
    params["context"] = json!({ "includeDeclaration": true });
    params
}

pub fn code_action_params(uri: &str, at: Range, diagnostics: &[Diagnostic]) -> Value {
    json!({
        "textDocument": { "uri": uri },
        "range": range_json(at),
        "context": { "diagnostics": diagnostics.iter().map(diagnostic_json).collect::<Vec<_>>() },
    })
}

pub fn formatting_params(uri: &str, tab_size: usize, insert_spaces: bool) -> Value {
    json!({ "textDocument": { "uri": uri }, "options": { "tabSize": tab_size, "insertSpaces": insert_spaces } })
}

pub fn range_formatting_params(uri: &str, range: Range, tab_size: usize, insert_spaces: bool) -> Value {
    json!({ "textDocument": { "uri": uri }, "range": range_json(range), "options": { "tabSize": tab_size, "insertSpaces": insert_spaces } })
}

/// A code-action request limited to one kind, such as `source.organizeImports`.
pub fn code_action_only_params(uri: &str, at: Range, kind: &str) -> Value {
    json!({ "textDocument": { "uri": uri }, "range": range_json(at), "context": { "diagnostics": [], "only": [kind] } })
}

pub fn document_symbol_params(uri: &str) -> Value {
    json!({ "textDocument": { "uri": uri } })
}

pub fn did_open_params(uri: &str, language_id: &str, version: i32, text: &str) -> Value {
    json!({ "textDocument": { "uri": uri, "languageId": language_id, "version": version, "text": text } })
}

pub fn did_change_params(uri: &str, version: i32, changes: &[ContentChange]) -> Value {
    let changes: Vec<Value> =
        changes.iter().map(|c| json!({ "range": range_json(c.range), "text": c.text })).collect();
    json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": changes })
}

pub fn text_document_position(uri: &str, at: Position) -> Value {
    json!({
        "textDocument": { "uri": uri },
        "position": { "line": at.line, "character": at.character },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_roundtrip_handles_spaces_and_unicode() {
        let path = if cfg!(windows) { PathBuf::from(r"C:\My Proj\é.rs") } else { PathBuf::from("/my proj/é.rs") };
        let uri = path_to_uri(&path).unwrap();
        assert!(uri.starts_with("file:///"), "{uri}");
        assert!(uri.contains("%20"));
        assert_eq!(uri_to_path(&uri).unwrap(), path);
        assert!(uri_to_path("https://example.com/a.rs").is_none());
    }

    #[test]
    fn diagnostics_parse_with_defaults_and_skip_malformed() {
        let uri = path_to_uri(&std::env::temp_dir().join("a.rs")).unwrap();
        let params = json!({
            "uri": uri,
            "diagnostics": [
                { "range": {"start":{"line":1,"character":2},"end":{"line":1,"character":5}},
                  "severity": 2, "message": "unused", "source": "rustc" },
                { "range": {"start":{"line":0,"character":0},"end":{"line":0,"character":1}}, "message": "no severity" },
                { "message": "no range" }
            ]
        });
        let (path, diags) = parse_diagnostics(&params).unwrap();
        assert_eq!(path, std::env::temp_dir().join("a.rs"));
        assert_eq!(diags.len(), 2);
        assert_eq!(diags[0].severity, Severity::Warning);
        assert_eq!(diags[0].range.start, Position { line: 1, character: 2 });
        assert_eq!(diags[1].severity, Severity::Error);
        assert!(parse_diagnostics(&json!({"uri": "untitled:1", "diagnostics": []})).is_none());
    }

    #[test]
    fn completion_accepts_list_or_array_and_sorts() {
        let list = json!({ "isIncomplete": false, "items": [
            { "label": "zeta", "sortText": "2" },
            { "label": "alpha", "kind": 3, "detail": "fn()", "sortText": "1",
              "textEdit": { "range": {"start":{"line":0,"character":0},"end":{"line":0,"character":2}}, "newText": "alpha()" } },
            { "label": "ins", "textEdit": { "newText": "ins",
              "insert": {"start":{"line":0,"character":1},"end":{"line":0,"character":2}},
              "replace": {"start":{"line":0,"character":1},"end":{"line":0,"character":9}} } },
            { "kind": 1 }
        ]});
        let items = parse_completion(&list);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        // Sorted by sortText, falling back to the label; the item without a label is dropped.
        assert_eq!(labels, ["alpha", "zeta", "ins"]);
        assert_eq!(items[0].edit.as_ref().unwrap().new_text, "alpha()");
        // InsertReplaceEdit uses the `insert` range.
        let ins = items.iter().find(|i| i.label == "ins").unwrap();
        assert_eq!(ins.edit.as_ref().unwrap().range.end.character, 2);

        assert_eq!(parse_completion(&json!([{ "label": "x" }])).len(), 1);
        assert!(parse_completion(&Value::Null).is_empty());
    }

    #[test]
    fn locations_parse_all_three_shapes() {
        let path = std::env::temp_dir().join("t.rs");
        let uri = path_to_uri(&path).unwrap();
        let r = json!({"start":{"line":4,"character":1},"end":{"line":4,"character":3}});
        let single = json!({ "uri": uri, "range": r });
        let link = json!({ "targetUri": uri, "targetRange": r, "targetSelectionRange": r });

        assert_eq!(parse_locations(&single).len(), 1);
        assert_eq!(parse_locations(&json!([single, link])).len(), 2);
        assert_eq!(parse_locations(&json!([link]))[0].range.start.line, 4);
        assert!(parse_locations(&Value::Null).is_empty());
    }

    #[test]
    fn progress_and_server_requests() {
        let begin = json!({ "token": "rustAnalyzer/Indexing", "value": { "kind": "begin", "title": "Indexing" } });
        let p = parse_progress(&begin).unwrap();
        assert_eq!((p.kind, p.title.as_deref()), (ProgressKind::Begin, Some("Indexing")));
        assert_eq!(parse_progress(&json!({ "token": 7, "value": {"kind": "end"} })).unwrap().token, "7");

        let cfg = answer_server_request("workspace/configuration", &json!({ "items": [{}, {}, {}] }));
        assert_eq!(cfg, json!([{}, {}, {}]));
        assert_eq!(answer_server_request("client/registerCapability", &json!({})), Value::Null);
        assert_eq!(answer_server_request("workspace/applyEdit", &json!({})), json!({ "applied": false }));
    }

    #[test]
    fn did_change_carries_ranges_and_text() {
        let change = ContentChange {
            range: Range { start: Position { line: 1, character: 0 }, end: Position { line: 1, character: 2 } },
            text: "x".into(),
        };
        let params = did_change_params("file:///a", 3, &[change]);
        assert_eq!(params["textDocument"]["version"], 3);
        assert_eq!(params["contentChanges"][0]["range"]["end"]["character"], 2);
        assert_eq!(params["contentChanges"][0]["text"], "x");
    }

    #[test]
    fn hover_accepts_markup_strings_and_arrays() {
        let markup = json!({ "contents": { "kind": "markdown", "value": "```rust\nfn f()\n```\n\nDocs" } });
        assert_eq!(parse_hover(&markup).unwrap(), "```rust\nfn f()\n```\n\nDocs");
        assert_eq!(parse_hover(&json!({ "contents": ["a", "", { "language": "x", "value": "b" }] })).unwrap(), "a\n\n```x\nb\n```");
        assert_eq!(parse_hover(&json!({ "contents": { "kind": "plaintext", "value": "a ``` *b*" } })).unwrap(), "````\na ``` *b*\n````");
        assert!(parse_hover(&json!({ "contents": "" })).is_none());
        assert!(parse_hover(&Value::Null).is_none());
    }

    #[test]
    fn signature_help_finds_the_active_parameter_range() {
        let by_text = json!({ "signatures": [{ "label": "f(a: i32, b: u8)", "activeParameter": 1,
            "parameters": [{ "label": "a: i32" }, { "label": "b: u8" }] }] });
        let h = parse_signature_help(&by_text).unwrap();
        assert_eq!(h.active, Some((10, 15)));
        let by_offsets = json!({ "activeParameter": 0, "signatures": [{ "label": "g(x)", "parameters": [{ "label": [2, 3] }] }] });
        assert_eq!(parse_signature_help(&by_offsets).unwrap().active, Some((2, 3)));
        assert!(parse_signature_help(&json!({ "signatures": [] })).is_none());
    }

    #[test]
    fn workspace_edits_parse_both_shapes() {
        let path = std::env::temp_dir().join("w.rs");
        let uri = path_to_uri(&path).unwrap();
        let edit = json!({ "range": {"start":{"line":0,"character":0},"end":{"line":0,"character":1}}, "newText": "z" });
        let changes = json!({ "changes": { uri.clone(): [edit.clone()] } });
        let doc_changes = json!({ "documentChanges": [{ "textDocument": { "uri": uri, "version": 1 }, "edits": [edit] }, { "kind": "rename" }] });
        for form in [changes, doc_changes] {
            let parsed = parse_workspace_edit(&form);
            assert_eq!(parsed.len(), 1);
            assert_eq!(parsed[0].0, path);
            assert_eq!(parsed[0].1[0].new_text, "z");
        }
    }

    #[test]
    fn document_symbols_flatten_with_depth_and_fall_back_to_flat_form() {
        let r = json!({"start":{"line":0,"character":0},"end":{"line":3,"character":1}});
        let name = json!({"start":{"line":1,"character":7},"end":{"line":1,"character":8}});
        let nested = json!([{ "name": "S", "kind": 23, "range": r, "selectionRange": name,
            "children": [{ "name": "f", "kind": 6, "range": r, "selectionRange": r }] }]);
        let symbols = parse_document_symbols(&nested);
        let shape: Vec<(&str, usize, &str)> = symbols.iter().map(|s| (s.name.as_str(), s.depth, s.kind_label())).collect();
        assert_eq!(shape, [("S", 0, "struct"), ("f", 1, "fn")]);
        // It is found at its name, and lasts to the end of its body.
        assert_eq!((symbols[0].range.end.line, symbols[0].end), (1, 3));
        let flat = json!([{ "name": "g", "kind": 12, "location": { "uri": "file:///a", "range": r } }]);
        assert_eq!(parse_document_symbols(&flat).len(), 1);
    }

    #[test]
    fn code_actions_carry_edits_and_commands() {
        let path = std::env::temp_dir().join("c.rs");
        let uri = path_to_uri(&path).unwrap();
        let actions = json!([
            { "title": "Fix", "kind": "quickfix", "isPreferred": true, "edit": { "changes": { uri: [
                { "range": {"start":{"line":0,"character":0},"end":{"line":0,"character":0}}, "newText": "x" }] } } },
            { "title": "Run", "command": { "title": "Run", "command": "rust-analyzer.run" } },
            { "title": "Bare", "command": "do.it" },
            { "kind": "no title" }
        ]);
        let parsed = parse_code_actions(&actions);
        assert_eq!(parsed.len(), 3);
        assert!(parsed[0].preferred && parsed[0].edit[0].1.len() == 1);
        assert_eq!(parsed[1].command.as_deref(), Some("rust-analyzer.run"));
        assert_eq!(parsed[2].command.as_deref(), Some("do.it"));
    }

    #[test]
    fn request_params_have_the_documented_shapes() {
        let at = Position { line: 2, character: 3 };
        assert_eq!(rename_params("file:///a", at, "n")["newName"], "n");
        assert_eq!(references_params("file:///a", at)["context"]["includeDeclaration"], true);
        let d = Diagnostic { range: Range::default(), severity: Severity::Warning, message: "m".into(), source: None };
        let p = code_action_params("file:///a", Range::default(), &[d]);
        assert_eq!(p["context"]["diagnostics"][0]["severity"], 2);
        assert_eq!(formatting_params("file:///a", 2, false)["options"]["insertSpaces"], false);
    }
}

#[cfg(test)]
mod extras_tests {
    #[test]
    fn on_type_triggers_and_params() {
        let init = serde_json::json!({ "capabilities": { "documentOnTypeFormattingProvider": { "firstTriggerCharacter": "}", "moreTriggerCharacter": [";", "\n"] } } });
        assert_eq!(on_type_triggers(&init), vec!["}", ";", "\n"]);
        assert!(on_type_triggers(&serde_json::json!({ "capabilities": {} })).is_empty());
        let p = on_type_formatting_params("file:///a.rs", Position { line: 4, character: 9 }, ";", 4, true);
        assert_eq!((p["ch"].as_str(), p["position"]["line"].as_u64(), p["options"]["tabSize"].as_u64()), (Some(";"), Some(4), Some(4)));
    }

    #[test]
    fn code_lenses_keep_unresolved_ones_for_resolving() {
        let r = |l: u64| serde_json::json!({ "start": { "line": l, "character": 0 }, "end": { "line": l, "character": 1 } });
        let result = serde_json::json!([
            { "range": r(3), "command": { "title": " 2 references ", "command": "x" } },
            { "range": r(7), "data": 1 },
            { "command": { "title": "no range" } }
        ]);
        let lenses = parse_code_lenses(&result);
        assert_eq!(lenses.len(), 2);
        assert_eq!((lenses[0].line, lenses[0].title.as_deref()), (3, Some("2 references")));
        assert_eq!((lenses[1].line, lenses[1].title.clone()), (7, None));
        assert_eq!(lens_title(&serde_json::json!({ "command": { "title": "Run" } })).as_deref(), Some("Run"));
        assert!(supports_code_lens(&serde_json::json!({ "capabilities": { "codeLensProvider": { "resolveProvider": true } } })));
        assert!(!supports_code_lens(&serde_json::json!({ "capabilities": {} })));
    }

    #[test]
    fn a_range_follows_its_text_through_an_edit() {
        let range = |a: (usize, usize), b: (usize, usize)| Range { start: Position { line: a.0, character: a.1 }, end: Position { line: b.0, character: b.1 } };
        let problem = range((5, 8), (5, 11));
        let after = |from, to, text: &str| problem.after_edit(range(from, to), text);
        assert_eq!(after((0, 0), (0, 0), "\n"), range((6, 8), (6, 11)), "a line above");
        assert_eq!(after((1, 0), (3, 0), ""), range((3, 8), (3, 11)), "two lines above removed");
        assert_eq!(after((5, 2), (5, 2), "\u{1f600}"), range((5, 10), (5, 13)), "text before it on its line");
        assert_eq!(after((5, 4), (5, 4), "x\r\n  "), range((6, 6), (6, 9)), "its line broken before it");
        assert_eq!(after((5, 8), (5, 8), "\n"), range((6, 0), (6, 3)));
        assert_eq!(after((5, 11), (5, 11), "abc"), problem, "typing after it");
        assert_eq!(after((5, 9), (5, 9), "abc"), range((5, 8), (5, 14)), "typing in it");
        assert_eq!(after((9, 0), (9, 5), "z"), problem);
        assert_eq!(after((4, 0), (6, 0), ""), range((4, 0), (4, 0)), "removed with its text");
    }

    #[test]
    fn hierarchy_answers_in_every_shape() {
        let item = |n: &str| serde_json::json!({ "name": n, "kind": 12, "detail": "mod a", "uri": "file:///C:/p/a.rs",
            "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 9, "character": 1 } },
            "selectionRange": { "start": { "line": 2, "character": 3 }, "end": { "line": 2, "character": 6 } } });
        let incoming = serde_json::json!([{ "from": item("caller"), "fromRanges": [] }]);
        let outgoing = serde_json::json!([{ "to": item("callee"), "fromRanges": [] }]);
        let plain = serde_json::json!([item("Base")]);
        for (v, name) in [(incoming, "caller"), (outgoing, "callee"), (plain, "Base")] {
            let out = parse_hierarchy_items(&v);
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].name, name);
            assert_eq!(out[0].location.range.start.line, 2, "the selection range wins over the whole range");
            assert_eq!(out[0].detail.as_deref(), Some("mod a"));
            assert_eq!((out[0].raw["name"].as_str(), out[0].kind_label()), (Some(name), "fn"));
        }
        assert!(parse_hierarchy_items(&serde_json::json!(null)).is_empty());
    }

    #[test]
    fn workspace_symbols_accept_both_shapes() {
        let result = serde_json::json!([
            { "name": "Buffer", "kind": 23, "containerName": "text", "location": { "uri": "file:///C:/p/a.rs", "range": { "start": { "line": 4, "character": 1 }, "end": { "line": 4, "character": 7 } } } },
            { "name": "len", "kind": 6, "containerName": "", "location": { "uri": "file:///C:/p/b.rs" } },
            { "name": "bad" }
        ]);
        let out = parse_workspace_symbols(&result);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].container.as_deref(), Some("text"));
        assert_eq!(out[0].location.range.start.line, 4);
        assert_eq!(out[0].kind_label(), "struct");
        assert_eq!(out[1].container, None);
        assert_eq!(out[1].location.range.start.line, 0);
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn semantic_tokens_are_decoded_from_relative_numbers() {
        let legend = vec!["variable".to_owned(), "function".to_owned()];
        // (line 0, col 4, len 3, variable) then (same line, +6, len 2, function) then (line 2, col 1, len 5, variable, modifier 1)
        let result = json!({ "data": [0, 4, 3, 0, 0, 0, 6, 2, 1, 0, 2, 1, 5, 0, 1] });
        let tokens = parse_semantic_tokens(&result, &legend);
        assert_eq!(
            tokens,
            vec![
                SemanticToken { line: 0, start: 4, length: 3, kind: "variable".into(), modifiers: 0 },
                SemanticToken { line: 0, start: 10, length: 2, kind: "function".into(), modifiers: 0 },
                SemanticToken { line: 2, start: 1, length: 5, kind: "variable".into(), modifiers: 1 },
            ]
        );
        assert!(parse_semantic_tokens(&json!(null), &legend).is_empty());
    }

    #[test]
    fn the_legend_and_capabilities_are_read_from_the_initialize_result() {
        let init = json!({ "capabilities": { "semanticTokensProvider": { "legend": { "tokenTypes": ["a", "b"], "tokenModifiers": [] }, "full": { "delta": true } }, "inlayHintProvider": { "resolveProvider": true } } });
        assert_eq!(semantic_legend(&init), Some(vec!["a".to_owned(), "b".to_owned()]));
        assert!(supports_full_semantic_tokens(&init) && supports_inlay_hints(&init));
        let none = json!({ "capabilities": {} });
        assert!(semantic_legend(&none).is_none() && !supports_full_semantic_tokens(&none) && !supports_inlay_hints(&none));
        assert!(!supports_full_semantic_tokens(&json!({ "capabilities": { "semanticTokensProvider": { "legend": { "tokenTypes": [] }, "range": true } } })));
    }

    #[test]
    fn inlay_hints_join_label_parts_and_padding_and_come_out_in_order() {
        let result = json!([
            { "position": { "line": 3, "character": 9 }, "label": [{ "value": ": " }, { "value": "Vec<i32>" }], "kind": 1 },
            { "position": { "line": 1, "character": 4 }, "label": "count:", "kind": 2, "paddingRight": true },
            { "position": { "line": 1, "character": 0 }, "label": "multi\nline" },
            { "position": { "line": 2, "character": 0 }, "label": "" }
        ]);
        let hints = parse_inlay_hints(&result);
        assert_eq!(hints.len(), 2);
        assert_eq!((hints[0].line, hints[0].character, hints[0].label.as_str(), hints[0].kind), (1, 4, "count: ", 2));
        assert_eq!((hints[1].line, hints[1].label.as_str()), (3, ": Vec<i32>"));
    }
}
