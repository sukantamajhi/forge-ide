//! Colours for a diff shown in one column as git wrote it: the inline diff of a file, and a commit with all its files.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use forge_core::patch::{self, LineKind, Patch, Unified, UnifiedLine};
use forge_syntax::Span;

use crate::diff_view::{line_spans, parse_target, MAX_COLOURED};
use crate::workspace::{Doc, Workspace};

pub(crate) struct UnifiedView {
    diff: Unified,
    /// The old and the new version of each file, or what the diff has of them. Empty when it is too long to colour.
    files: Vec<Sides>,
    /// Where each line of the diff is in its version of the file.
    at: Vec<usize>,
    spans: RefCell<HashMap<usize, Vec<Span>>>,
}

struct Sides {
    path: PathBuf,
    texts: [String; 2],
    /// Read when one of its lines is first drawn: a commit can have hundreds of files.
    docs: OnceCell<[Doc; 2]>,
}

fn side(line: &UnifiedLine) -> usize {
    usize::from(line.kind != LineKind::Del)
}

/// The lines the diff has of each file, in both versions, and where in them each line of the diff went.
fn pieces(diff: &Unified, lines: &[String]) -> (Vec<[String; 2]>, Vec<usize>) {
    let mut files = vec![[Vec::<&str>::new(), Vec::new()]; diff.files.len()];
    let mut at = vec![0; lines.len()];
    for (i, line) in diff.lines.iter().enumerate() {
        let Some(line) = line else { continue };
        let Some(sides) = files.get_mut(line.file) else { continue };
        let text = lines[i].get(1..).unwrap_or("");
        at[i] = sides[side(line)].len();
        sides[side(line)].push(text);
        if line.kind == LineKind::Context {
            sides[0].push(text);
        }
    }
    (files.into_iter().map(|sides| sides.map(|s| s.join("\n"))).collect(), at)
}

impl UnifiedView {
    /// What line `i` of the diff is. `None` for what is not in a file.
    pub fn line(&self, i: usize) -> Option<&UnifiedLine> {
        self.diff.lines.get(i)?.as_ref()
    }

    pub fn has_files(&self) -> bool {
        !self.diff.files.is_empty()
    }
}

impl Workspace {
    pub(crate) fn unified_view<'a>(&self, doc: &'a Doc) -> &'a UnifiedView {
        doc.unified.get_or_init(|| Box::new(self.read_unified(doc)))
    }

    fn read_unified(&self, doc: &Doc) -> UnifiedView {
        let lines: Vec<String> = (0..doc.buffer.len_lines()).map(|i| doc.buffer.line(i)).collect();
        let diff = patch::unified(&lines);
        let (mut files, mut at) = (Vec::new(), Vec::new());
        if lines.iter().map(String::len).sum::<usize>() <= MAX_COLOURED {
            // The file itself is at hand for the diff of one file, and says more than the lines around the changes.
            let whole = parse_target(&doc.path).and_then(|target| {
                let rows = patch::parse(&doc.buffer.text()).as_ref().map(Patch::side_by_side)?;
                self.diff_sides(&target.rel, &rows)
            });
            if let Some(docs) = whole.filter(|_| diff.files.len() == 1) {
                at = diff.lines.iter().map(|l| l.as_ref().map_or(0, |l| l.number.saturating_sub(1))).collect();
                files.push(Sides { path: PathBuf::new(), texts: Default::default(), docs: OnceCell::from(docs) });
            } else {
                let (texts, places) = pieces(&diff, &lines);
                at = places;
                files = diff.files.iter().zip(texts).map(|(name, texts)| Sides { path: Path::new(name).to_path_buf(), texts, docs: OnceCell::new() }).collect();
            }
        }
        UnifiedView { diff, files, at, spans: Default::default() }
    }

    /// The syntax colours of line `i` of a diff, by the columns of the line without the `+`, `-` or space it begins with.
    pub(crate) fn unified_spans(&self, view: &UnifiedView, i: usize) -> Vec<Span> {
        let Some((line, sides)) = view.line(i).and_then(|l| Some((l, view.files.get(l.file)?))) else { return Vec::new() };
        if let Some(spans) = view.spans.borrow().get(&i) {
            return spans.clone();
        }
        let docs = sides.docs.get_or_init(|| sides.texts.each_ref().map(|text| self.coloured_doc(&sides.path, text)));
        let spans = line_spans(&docs[side(line)], view.at[i]);
        view.spans.borrow_mut().insert(i, spans.clone());
        spans
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_a_commit_are_put_together_by_file_and_version() {
        let text = "commit 1\n\ndiff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -5,2 +5,3 @@\n fn a() {\n-    one();\n+    two();\n+    three();\n@@ -90 +91 @@\n-x\n+y\ndiff --git a/b.py b/b.py\n--- /dev/null\n+++ b/b.py\n@@ -0,0 +1 @@\n+pass";
        let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let diff = patch::unified(&lines);
        let (texts, at) = pieces(&diff, &lines);
        assert_eq!(texts, [["fn a() {\n    one();\nx".to_owned(), "fn a() {\n    two();\n    three();\ny".to_owned()], [String::new(), "pass".to_owned()]]);
        for (i, line) in diff.lines.iter().enumerate() {
            if let Some(l) = line {
                assert_eq!(texts[l.file][side(l)].split('\n').nth(at[i]), Some(&lines[i][1..]), "line {i}");
            }
        }
    }
}
