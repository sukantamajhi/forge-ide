//! The Outline section at the bottom of the Explorer: the symbols of the open file as a tree, following the caret.
//! They come from the language server when there is one, else from a quick scan of the text.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use forge_core::fuzzy::rank;
use forge_core::outline::{enclosing, scan, OutlineItem};
use forge_core::theme::Theme;
use forge_lsp::document_symbol_params;
use gpui::{div, prelude::*, px, rgb, uniform_list, AnyElement, Context, MouseButton, MouseDownEvent, ScrollStrategy};
use std::ops::Range;

use crate::controls::Control;
use crate::lsp::RequestTag;
use crate::workspace::{Focus, Item, ItemAction, OverlayKind, SidebarView, Workspace};

/// How long the file has to stay unchanged before its outline is rebuilt.
const SETTLE: Duration = Duration::from_millis(350);
/// How often a server that answers with an error is asked again.
const OUTLINE_TRIES: u32 = 3;
const HEADER_HEIGHT: f32 = 26.0;
const BODY_HEIGHT: f32 = 240.0;
const ROW_HEIGHT: f32 = 22.0;

/// The icon of a kind of symbol, its colour (types stand out, functions next), and the kind in full.
pub(crate) fn kind_icon(kind: &str, t: &Theme) -> (char, u32, &'static str) {
    use crate::codicons::*;
    match kind {
        "fn" => (SYMBOL_METHOD, t.info, "function"),
        "class" => (SYMBOL_CLASS, t.accent, "class"),
        "struct" => (SYMBOL_STRUCT, t.accent, "struct"),
        "enum" => (SYMBOL_ENUM, t.accent, "enum"),
        "trait" => (SYMBOL_INTERFACE, t.accent, "trait"),
        "interface" => (SYMBOL_INTERFACE, t.accent, "interface"),
        "type" => (SYMBOL_TYPE, t.accent, "type"),
        "impl" => (SYMBOL_CLASS, t.dim, "implementation"),
        "mod" => (SYMBOL_NAMESPACE, t.dim, "module"),
        "field" => (SYMBOL_FIELD, t.dim, "field"),
        "variant" => (SYMBOL_ENUM_MEMBER, t.dim, "enum member"),
        "const" => (SYMBOL_CONSTANT, t.dim, "constant or variable"),
        "#" => (SYMBOL_HEADING, t.dim, "heading"),
        _ => (SYMBOL_MISC, t.dim, "symbol"),
    }
}

impl Workspace {
    /// Rebuild the outline when the file in front, or its text, changed and has settled. True if the list changed.
    pub fn refresh_outline(&mut self) -> bool {
        let current = self.active_doc().filter(|d| !d.diff && !d.is_page()).map(|d| (d.path.clone(), d.revision));
        let Some(key) = current else {
            let had = !self.outline_items.is_empty();
            self.outline_items.clear();
            self.outline_key = None;
            self.outline_seen = None;
            return had;
        };
        if self.outline_key.as_ref() == Some(&key) || !(self.outline_open || self.settings.breadcrumbs) {
            return false;
        }
        if self.outline_seen.as_ref() != Some(&key) {
            // A different file shows its own list at once; the same file waits for typing to pause.
            let other_file = self.outline_seen.as_ref().is_none_or(|(p, _)| p != &key.0);
            self.outline_seen = Some(key.clone());
            self.outline_changed = Instant::now();
            if !other_file {
                return false;
            }
        } else if self.outline_changed.elapsed() < SETTLE {
            return false;
        }
        self.outline_key = Some(key.clone());
        self.outline_request.1 = false;
        let target = self.lsp_target();
        // What the server said last stays while it is asked again: a quick scan in between would make the list jump.
        let served = target.is_some() && self.outline_served.as_ref() == Some(&key.0);
        if !served {
            self.scan_outline();
        }
        // A language server knows better (it sees methods, fields, ...): ask, and swap its answer in.
        if let Some((language, uri, _)) = target {
            self.outline_request = (self.outline_request.0 + 1, true, if served { self.outline_request.2 } else { 0 });
            self.lsp.request(language, "textDocument/documentSymbol", document_symbol_params(&uri), RequestTag::Outline(self.outline_request.0));
        }
        !served
    }

    fn scan_outline(&mut self) {
        self.outline_served = None;
        self.outline_items = self.active_doc().map(|d| scan(&d.path, &d.buffer.text())).unwrap_or_default();
        self.outline_followed.set(None);
    }

    /// The server's answer to outline request `id`. An error (the file changed meanwhile) comes as null.
    pub(crate) fn apply_outline(&mut self, id: u64, result: &serde_json::Value) {
        if self.outline_request.0 != id || !self.outline_request.1 {
            return;
        }
        self.outline_request.1 = false;
        let symbols = forge_lsp::parse_document_symbols(result);
        if symbols.is_empty() {
            if result.is_null() && self.outline_request.2 < OUTLINE_TRIES {
                self.outline_request.2 += 1;
                self.outline_key = None;
                self.outline_changed = Instant::now();
            } else if self.outline_served.is_some() {
                self.scan_outline();
            }
            return;
        }
        self.outline_request.2 = 0;
        self.outline_served = self.outline_key.as_ref().map(|(path, _)| path.clone());
        self.outline_items = symbols
            .iter()
            .map(|s| OutlineItem { name: s.name.clone(), kind: s.kind_label(), line: s.range.start.line, col: s.range.start.character, depth: s.depth, end: Some(s.end) })
            .collect();
    }

    /// Open the Outline section and show the Explorer (the Outline command).
    pub fn reveal_outline(&mut self) {
        self.sidebar_visible = true;
        self.sidebar_view = SidebarView::Explorer;
        self.outline_open = true;
        self.outline_key = None;
    }

    /// The entry the caret is in: the last one that starts on or before its line.
    fn outline_active(&self) -> Option<usize> {
        let (doc, view) = self.active_doc().zip(self.active_view())?;
        let (line, _) = doc.buffer.utf16_point(view.selections.primary().head);
        self.outline_items.iter().rposition(|item| item.line <= line)
    }

    /// The symbols the caret is inside, outermost first, as indices of the outline.
    pub(crate) fn symbols_at_caret(&self) -> Vec<usize> {
        // The outline is of the file it was last made for, which is not yet this one just after a change of tab.
        let Some((doc, view)) = self.active_doc().zip(self.active_view()).filter(|(d, _)| self.outline_key.as_ref().is_some_and(|(p, _)| *p == d.path)) else { return Vec::new() };
        let (line, _) = doc.buffer.utf16_point(view.selections.primary().head);
        enclosing(&self.outline_items, line)
    }

    /// Pick from the symbols of the open file, starting at `ix`.
    pub(crate) fn open_file_symbols(&mut self, ix: usize) {
        self.open_overlay(OverlayKind::FileSymbols, "");
        self.select_in_overlay(ix);
    }

    pub(crate) fn outline_symbol_items(&self, query: &str) -> Vec<Item> {
        let names: Vec<&str> = self.outline_items.iter().map(|s| s.name.as_str()).collect();
        rank(query, &names, 2000)
            .into_iter()
            .map(|(i, m)| {
                let s = &self.outline_items[i];
                // A list that is filtered is not a tree any more.
                let indent = if query.trim().is_empty() { s.depth } else { 0 };
                Item {
                    label: format!("{}{}", "    ".repeat(indent), s.name),
                    detail: format!("{}, line {}", kind_icon(s.kind, &self.theme).2, s.line + 1),
                    positions: m.positions,
                    action: ItemAction::Symbol(s.line, s.col),
                }
            })
            .collect()
    }

    /// Pick from what is in `folder`, starting at the open file.
    pub(crate) fn browse_folder(&mut self, folder: PathBuf) {
        self.open_overlay(OverlayKind::Browse(folder), "");
        let open = self.active_doc().map(|d| d.path.clone());
        let at = self.overlay.as_ref().and_then(|o| o.items.iter().position(|i| matches!(&i.action, ItemAction::File(p) if Some(p) == open.as_ref())));
        self.select_in_overlay(at.unwrap_or(0));
    }

    /// The folders in `folder`, then the files, and the way up (as far as the project goes).
    pub(crate) fn folder_items(&self, folder: &Path, query: &str) -> Vec<Item> {
        let mut entries: Vec<(bool, String)> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| (!e.path().is_dir(), e.file_name().to_string_lossy().into_owned()))
            .filter(|(_, name)| name != ".git")
            .collect();
        entries.sort_by_cached_key(|(file, name)| (*file, name.to_lowercase()));
        let names: Vec<&str> = entries.iter().map(|(_, name)| name.as_str()).collect();
        let up = (query.trim().is_empty() && folder != self.root()).then(|| folder.parent()).flatten().map(|parent| Item {
            label: "..".to_owned(),
            detail: "up one folder".to_owned(),
            positions: Vec::new(),
            action: ItemAction::Browse(parent.to_path_buf()),
        });
        let found = rank(query, &names, 2000).into_iter().map(|(i, m)| {
            let (file, name) = &entries[i];
            let path = folder.join(name);
            Item {
                label: name.clone(),
                detail: if *file { String::new() } else { "folder".to_owned() },
                positions: m.positions,
                action: if *file { ItemAction::File(path) } else { ItemAction::Browse(path) },
            }
        });
        up.into_iter().chain(found).collect()
    }

    fn select_in_overlay(&mut self, ix: usize) {
        if let Some(overlay) = self.overlay.as_mut().filter(|o| ix < o.items.len()) {
            overlay.selected = ix;
            overlay.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Center);
        }
    }

    pub fn render_outline(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme.clone();
        let open = self.outline_open;
        let header = div()
            .id("outline-header")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(HEADER_HEIGHT))
            .pl_2()
            .pr_2()
            .border_t_1()
            .border_color(rgb(t.border))
            .cursor_pointer()
            .text_xs()
            .text_color(rgb(t.dim))
            .hover(|s| s.bg(rgb(t.tab_active)))
            .control(&self.stop())
            .on_click(cx.listener(|this, _, _, cx| {
                this.outline_open = !this.outline_open;
                this.outline_key = None;
                cx.notify();
            }))
            .child(crate::icons::glyph(if open { crate::codicons::CHEVRON_DOWN } else { crate::codicons::CHEVRON_RIGHT }, 0.875, t.dim))
            .child("OUTLINE");
        let mut section = div().flex().flex_col().flex_none().child(header);
        if !open {
            return section.into_any_element();
        }
        if self.outline_items.is_empty() {
            let note = if self.active_doc().is_some() { "No symbols found in the active editor." } else { "No editor is open." };
            section = section.child(div().h(px(BODY_HEIGHT)).px_3().py_2().text_xs().text_color(rgb(t.dim)).child(note));
            return section.into_any_element();
        }
        // Scroll to follow the caret, but only when it moves to another entry.
        let active = self.outline_active();
        if active != self.outline_followed.get() {
            self.outline_followed.set(active);
            if let Some(ix) = active {
                self.outline_scroll.scroll_to_item(ix, ScrollStrategy::Center);
            }
        }
        let count = self.outline_items.len();
        let list = uniform_list(
            "outline",
            count,
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                let t = this.theme.clone();
                let active = this.outline_active();
                range
                    .filter_map(|ix| this.outline_items.get(ix).cloned().map(|item| (ix, item)))
                    .map(|(ix, item): (usize, OutlineItem)| {
                        let (line, col) = (item.line, item.col);
                        let (icon, color, kind) = kind_icon(item.kind, &t);
                        div()
                            .id(("outline-row", ix))
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .h(px(ROW_HEIGHT))
                            .pl(px(10.0 + item.depth as f32 * 12.0))
                            .pr(px(crate::scroll::ROW_END))
                            .cursor_pointer()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(rgb(t.text))
                            .when(active == Some(ix), |d| d.bg(rgb(t.tab_active)))
                            .hover(|s| s.bg(rgb(t.tab_active)))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.place_caret_utf16(line, col);
                                this.focus = Focus::Editor;
                                cx.notify();
                            }))
                            // The name may be cut off, and the icon does not say its kind in words.
                            .tooltip(this.tooltip(&format!("{} ({kind})", item.name), None))
                            .child(crate::icons::glyph(icon, 1.0, color))
                            .child(crate::icons::label(item.name).flex_1())
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.outline_scroll.clone())
        .h(px(BODY_HEIGHT));
        section.child(div().relative().child(list).child(self.list_scrollbar(("outline", 0), &self.outline_scroll, crate::scroll::GRIP))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_a_scan_or_a_server_reports_has_its_own_icon() {
        let t = Theme::dark();
        let source = "struct A;\nenum B {}\ntrait C {}\nimpl A {}\nmod d {}\ntype F = u8;\nfn g() {}\n";
        let mut kinds: Vec<&str> = scan(std::path::Path::new("a.rs"), source).iter().map(|i| i.kind).collect();
        assert_eq!(kinds.len(), 7);
        kinds.extend(scan(std::path::Path::new("a.md"), "# Title\n").iter().map(|i| i.kind));
        // 26 is the last kind the protocol has; those without a word of their own are "sym".
        let position = forge_lsp::Position { line: 0, character: 0 };
        let range = forge_lsp::Range { start: position, end: position };
        kinds.extend((1..=26).map(|kind| forge_lsp::Symbol { name: String::new(), kind, range, depth: 0, end: 0 }.kind_label()));
        for kind in kinds.into_iter().filter(|k| *k != "sym") {
            assert_ne!(kind_icon(kind, &t).0, crate::codicons::SYMBOL_MISC, "{kind}");
        }
    }
}
