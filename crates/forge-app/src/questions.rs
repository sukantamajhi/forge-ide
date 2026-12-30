//! Questions before something is done that cannot (or not easily) be undone: a dialog with a button that does it, and Cancel.

use std::path::Path;

use crate::workspace::{Item, ItemAction, OverlayKind, Workspace};

/// What is asked, what follows from it, and the button that goes ahead.
pub(crate) struct Question {
    pub title: String,
    pub text: String,
    pub yes: &'static str,
}

impl Question {
    pub fn items(&self) -> Vec<Item> {
        [self.yes, "Cancel"].map(|label| Item { label: label.to_owned(), detail: String::new(), positions: Vec::new(), action: ItemAction::Answer }).into()
    }
}

fn name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// `replacement` is what the matches of a search are replaced by.
pub(crate) fn question(kind: &OverlayKind, replacement: &str) -> Option<Question> {
    let trash = forge_core::fileops::TRASH;
    let lost = "This cannot be undone.";
    let ask = |title: String, text: String, yes| Some(Question { title, text, yes });
    match kind {
        OverlayKind::ConfirmDelete(path) => ask(format!("Delete {}?", name(path)), format!("It is moved to the {trash}."), "Delete"),
        OverlayKind::ConfirmMove { from, dir } => ask(format!("Move {} into {}?", name(from), name(dir)), "To copy instead, hold Ctrl while dropping.".to_owned(), "Move"),
        OverlayKind::ConfirmReplace { matches, files } => ask(
            format!("Replace {matches} match{} in {files} file{}?", if *matches == 1 { "" } else { "es" }, plural(*files)),
            format!("{} Files with unsaved changes are skipped.", if replacement.is_empty() { "The matches are deleted.".to_owned() } else { format!("They become \u{201c}{replacement}\u{201d}.") }),
            "Replace",
        ),
        OverlayKind::ConfirmDiscard { rel, untracked: true } => ask(format!("Delete {}?", name(Path::new(rel))), format!("Git does not track this file. It is moved to the {trash}."), "Delete"),
        OverlayKind::ConfirmDiscard { rel, untracked: false } => ask(format!("Discard the changes in {}?", name(Path::new(rel))), format!("All its unstaged changes are lost. {lost}"), "Discard"),
        OverlayKind::ConfirmDiscardMany { files } => {
            let untracked = files.iter().filter(|(_, u)| *u).count();
            let also = if untracked > 0 { format!(" The {untracked} that Git does not track go to the {trash}.") } else { String::new() };
            ask(format!("Discard the changes in {} file{}?", files.len(), plural(files.len())), format!("All unstaged changes in them are lost. {lost}{also}"), "Discard")
        }
        OverlayKind::ConfirmDiscardHunk { rel, what, .. } => ask(format!("Discard {what} in {}?", name(Path::new(rel))), lost.to_owned(), "Discard"),
        _ => None,
    }
}

impl Workspace {
    pub(crate) fn question(&self, kind: &OverlayKind) -> Option<Question> {
        question(kind, self.search.replace.text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_question_names_what_it_is_about_and_can_be_cancelled() {
        let kinds = [
            (OverlayKind::ConfirmDelete("a/b.txt".into()), "Delete b.txt?"),
            (OverlayKind::ConfirmMove { from: "a/b.txt".into(), dir: "c/d".into() }, "Move b.txt into d?"),
            (OverlayKind::ConfirmReplace { matches: 1, files: 1 }, "Replace 1 match in 1 file?"),
            (OverlayKind::ConfirmDiscard { rel: "a/b.txt".into(), untracked: false }, "Discard the changes in b.txt?"),
            (OverlayKind::ConfirmDiscardMany { files: vec![("a".into(), true), ("b".into(), false)] }, "Discard the changes in 2 files?"),
            (OverlayKind::ConfirmDiscardHunk { rel: "b.txt".into(), patch: String::new(), what: "2 lines".into() }, "Discard 2 lines in b.txt?"),
        ];
        for (kind, title) in kinds {
            let question = question(&kind, "").unwrap();
            assert_eq!(question.title, title);
            assert!(kind.is_dialog() && question.items().last().is_some_and(|i| i.label == "Cancel"));
        }
        assert!(question(&OverlayKind::GoToLine, "").is_none());
    }
}
