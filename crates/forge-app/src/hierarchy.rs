//! Call and type hierarchies: a tree in the References panel. Its root is the symbol the caret was on; opening a row asks
//! the language server for what calls it (or what it calls, or its types) in turn.

use forge_lsp::HierarchyItem;
use forge_syntax::Language;
use serde_json::{json, Value};

use crate::lsp::{HierarchyKind, RequestTag};
use crate::workspace::{PanelView, RefEntry, Workspace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Branch {
    Closed,
    /// The server was asked.
    Loading,
    Open,
    /// The server said there is nothing.
    Empty,
}

/// What a row of the References panel has besides its place when it is part of a tree.
pub(crate) struct Node {
    pub id: u64,
    pub depth: usize,
    pub branch: Branch,
    pub symbol: &'static str,
    kind: HierarchyKind,
    language: Language,
    raw: Value,
}

fn entry(item: HierarchyItem, id: u64, depth: usize, kind: HierarchyKind, language: Language) -> RefEntry {
    let preview = match &item.detail {
        Some(detail) => format!("{}  {detail}", item.name),
        None => item.name.clone(),
    };
    let symbol = item.kind_label();
    RefEntry { location: item.location, preview, node: Some(Node { id, depth, branch: Branch::Closed, symbol, kind, language, raw: item.raw }) }
}

fn depth(entry: &RefEntry) -> usize {
    entry.node.as_ref().map_or(0, |n| n.depth)
}

/// How many rows after `ix` are inside it.
fn inside(entries: &[RefEntry], ix: usize) -> usize {
    entries[ix + 1..].iter().take_while(|e| depth(e) > depth(&entries[ix])).count()
}

impl Workspace {
    /// The number beside the title of the References panel: of a tree, what is right below its root.
    pub(crate) fn reference_count(&self) -> usize {
        self.references.iter().filter(|e| e.node.as_ref().is_none_or(|n| n.depth == 1)).count()
    }

    pub(crate) fn start_hierarchy(&mut self, kind: HierarchyKind, item: HierarchyItem, language: Language) {
        self.hierarchy_ids += 1;
        self.references = vec![entry(item, self.hierarchy_ids, 0, kind, language)];
        self.references_title = kind.title();
        self.reference_selected = 0;
        self.panel_view = PanelView::References;
        self.panel_visible = true;
        self.toggle_branch(0);
    }

    /// Open row `ix` of a tree, or close it.
    pub(crate) fn toggle_branch(&mut self, ix: usize) {
        let Some(node) = self.references.get_mut(ix).and_then(|e| e.node.as_mut()) else { return };
        match node.branch {
            Branch::Closed => {
                node.branch = Branch::Loading;
                let (language, kind, params, id) = (node.language, node.kind, json!({ "item": node.raw }), node.id);
                self.lsp.request(language, kind.method(), params, RequestTag::HierarchyResult(kind, id));
            }
            Branch::Open => {
                node.branch = Branch::Closed;
                let gone = inside(&self.references, ix);
                self.references.drain(ix + 1..=ix + gone);
                if self.reference_selected > ix {
                    self.reference_selected = if self.reference_selected <= ix + gone { ix } else { self.reference_selected - gone };
                }
            }
            Branch::Loading | Branch::Empty => {}
        }
    }

    pub(crate) fn fill_branch(&mut self, kind: HierarchyKind, id: u64, items: Vec<HierarchyItem>) {
        // The tree may have been replaced, or the row closed with the one above it.
        let Some(ix) = self.references.iter().position(|e| e.node.as_ref().is_some_and(|n| n.id == id && n.branch == Branch::Loading)) else { return };
        let Some(node) = self.references[ix].node.as_mut() else { return };
        node.branch = if items.is_empty() { Branch::Empty } else { Branch::Open };
        let (below, language) = (node.depth + 1, node.language);
        let count = items.len().min(500);
        let rows: Vec<RefEntry> = items
            .into_iter()
            .take(count)
            .map(|item| {
                self.hierarchy_ids += 1;
                entry(item, self.hierarchy_ids, below, kind, language)
            })
            .collect();
        self.references.splice(ix + 1..ix + 1, rows);
        if self.reference_selected > ix {
            self.reference_selected += count;
        }
        if below == 1 {
            let title = kind.title().to_lowercase();
            self.set_status(if count == 0 { format!("No {title} found") } else { format!("{title}: {count}") });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_inside_a_row_ends_at_the_next_one_as_deep() {
        let position = forge_lsp::Position { line: 0, character: 0 };
        let row = |depth| {
            let item = HierarchyItem { name: "f".into(), detail: None, kind: 12, location: forge_lsp::Location { path: "a.rs".into(), range: forge_lsp::Range { start: position, end: position } }, raw: Value::Null };
            entry(item, 0, depth, HierarchyKind::IncomingCalls, Language::Rust)
        };
        let rows: Vec<RefEntry> = [0, 1, 2, 3, 1, 2].map(row).into();
        assert_eq!([0, 1, 2, 3, 4, 5].map(|ix| inside(&rows, ix)), [5, 2, 1, 0, 1, 0]);
        assert_eq!(rows[1].node.as_ref().unwrap().symbol, "fn");
    }
}
