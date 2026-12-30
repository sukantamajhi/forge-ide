//! Syntax colours for code outside the editor: the code blocks of Markdown and of Claude's answers.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use forge_core::theme::Theme;
use forge_syntax::{Language, Span, Syntax};
use forge_text::Buffer;
use gpui::{rgb, HighlightStyle};

/// The coloured spans of each line of a block.
pub(crate) type Lines = Rc<Vec<Vec<Span>>>;

/// A longer block is shown plain.
const MAX_BLOCK: usize = 64 * 1024;
/// A page is drawn many times over, so its blocks are kept; an answer that is still arriving leaves many behind.
const KEEP: usize = 400;

#[derive(Default)]
pub(crate) struct CodeColors {
    kept: RefCell<HashMap<u64, Lines>>,
}

impl CodeColors {
    /// The colours of `code`, written in the language a Markdown fence calls `lang`. `None` when that is not a language
    /// Bracer knows.
    pub fn lines(&self, lang: &str, code: &str) -> Option<Lines> {
        self.lines_in(Language::from_name(lang.split([' ', ',', '{', ':']).next()?)?, code)
    }

    pub fn lines_in(&self, language: Language, code: &str) -> Option<Lines> {
        if code.len() > MAX_BLOCK {
            return None;
        }
        let mut hasher = DefaultHasher::new();
        (language.name(), code).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(lines) = self.kept.borrow().get(&key) {
            return Some(lines.clone());
        }
        let buffer = Buffer::new(code);
        let mut syntax = Syntax::new(language)?;
        syntax.parse(buffer.rope(), &[]);
        let lines: Lines = Rc::new(syntax.highlight_lines(buffer.rope(), 0..buffer.len_lines()));
        let mut kept = self.kept.borrow_mut();
        if kept.len() >= KEEP {
            kept.clear();
        }
        kept.insert(key, lines.clone());
        Some(lines)
    }
}

/// `spans` as text runs; `byte_of_col` has the byte offset of each column, and of the end.
pub(crate) fn runs(spans: &[Span], byte_of_col: &[usize], t: &Theme) -> Vec<(Range<usize>, HighlightStyle)> {
    spans
        .iter()
        .filter(|s| s.end_col < byte_of_col.len() && s.start_col < s.end_col)
        .map(|s| (byte_of_col[s.start_col]..byte_of_col[s.end_col], HighlightStyle { color: Some(rgb(t.syntax_color(s.class)).into()), ..Default::default() }))
        .collect()
}

/// Where each column of `line` begins, and where the line ends.
pub(crate) fn byte_offsets(line: &str) -> Vec<usize> {
    line.char_indices().map(|(at, _)| at).chain([line.len()]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fenced_block_is_coloured_in_its_language_and_kept() {
        let colors = CodeColors::default();
        let code = "fn main() {\n    let s = \"é\"; // note\n}";
        let lines = colors.lines("rust", code).unwrap();
        assert_eq!(lines.len(), 3);
        assert!(!lines[0].is_empty() && !lines[1].is_empty());
        assert!(Rc::ptr_eq(&lines, &colors.lines("rust,no_run", code).unwrap()));
        assert!(colors.lines("mermaid", code).is_none());
        assert!(colors.lines("", code).is_none());
        // The spans fit the line, letters of more than one byte included.
        let line = "    let s = \"é\"; // note";
        let runs = runs(&lines[1], &byte_offsets(line), &Theme::dark());
        assert!(!runs.is_empty());
        assert!(runs.iter().all(|(r, _)| line.get(r.clone()).is_some()));
        assert!(runs.windows(2).all(|w| w[0].0.end <= w[1].0.start));
    }
}
