//! Keeping up with what happens without a click: files changed by other programs, and searches that start while typing.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use forge_core::disk_watch;
use forge_core::settings::config_dir;

use crate::workspace::{same_path, Workspace};

/// How long the typing has to pause before the project is searched, and before Open VSX is asked (VS Code's values).
const SEARCH_PAUSE: Duration = Duration::from_millis(300);
const EXT_PAUSE: Duration = Duration::from_millis(500);

/// Tells when a text box has been left alone for a moment after its text changed, however it was changed.
#[derive(Default)]
pub(crate) struct Settled {
    seen: String,
    since: Option<Instant>,
}

impl Settled {
    /// True once per change, `pause` after the last one.
    pub fn check(&mut self, text: &str, pause: Duration, now: Instant) -> bool {
        if self.seen != text {
            self.seen = text.to_owned();
            self.since = Some(now);
        }
        let due = self.since.is_some_and(|at| now.duration_since(at) >= pause);
        if due {
            self.since = None;
        }
        due
    }
}

impl Workspace {
    /// Search for what is typed in the Search and Extensions views once the typing pauses.
    pub(crate) fn search_as_typed(&mut self) -> bool {
        let now = Instant::now();
        let mut started = false;
        if self.search.typed.check(self.search.query.text(), SEARCH_PAUSE, now) && self.search.query.text() != self.search.searched {
            self.start_search();
            started = true;
        }
        let panel = &mut self.ext_panel;
        if panel.typed.check(panel.query.text().trim(), EXT_PAUSE, now) && panel.query.text().trim() != panel.shown_query {
            self.start_panel_search();
            started = true;
        }
        started
    }

    /// Pick up what other programs changed: re-read open files, list new files in the explorer, apply edited settings.
    pub(crate) fn watch_disk(&mut self) -> bool {
        let (docs, tree) = (&self.docs, &self.tree);
        let changes = self.disk.poll(|| {
            let files = docs.iter().filter(|d| !d.untitled && d.path.is_absolute()).map(|d| d.path.clone());
            files.chain(tree.open_folders()).chain(["settings.json", "keybindings.json"].map(|name| config_dir().join(name))).collect()
        });
        if changes.is_empty() {
            return false;
        }
        let folders = self.tree.open_folders();
        let mut listed = false;
        for (path, stamp) in changes {
            if folders.contains(&path) {
                listed = true;
                continue;
            }
            // Bracer's own save, or a deleted file: the tab keeps its text.
            if stamp.is_none() || self.disk_written.get(&path) == stamp.as_ref() {
                continue;
            }
            if path.parent() == Some(config_dir().as_path()) {
                self.reload_config_if_needed(&path);
            }
            let Some(ix) = self.doc_index(&path) else { continue };
            if !self.docs[ix].dirty {
                self.reload_doc(ix);
            } else if self.disk_conflicts.insert(path.clone()) {
                self.warn(format!("{} changed on disk while it has unsaved edits. Saving replaces what is on disk.", self.display_path(&path)));
            }
        }
        if listed {
            self.refresh_tree();
            self.refresh_file_index();
        }
        self.git_request_refresh();
        true
    }

    /// List the explorer again, keeping the selected entry selected.
    pub(crate) fn refresh_tree(&mut self) {
        let selected: Option<PathBuf> = self.explorer_selected.and_then(|i| self.tree.entries.get(i)).map(|e| e.path.clone());
        self.tree.refresh();
        self.explorer_selected = selected.and_then(|p| self.tree.index_of(&p));
    }

    /// Remember that Bracer itself wrote `path`, so its new date is not taken for someone else's change.
    pub(crate) fn note_written(&mut self, path: &std::path::Path) {
        self.disk_conflicts.retain(|p| !same_path(p, path));
        if let Some(stamp) = disk_watch::stamp(path) {
            self.disk_written.insert(path.to_path_buf(), stamp);
        }
    }
}

/// Where the char at `offset` of `old` is in `new`, when the two differ in one place: before that place it stays,
/// after it it moves along, inside it it goes to the end of the new text there.
pub(crate) fn moved_offset(old: &str, new: &str, offset: usize) -> usize {
    let same_start = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let (old_len, new_len) = (old.chars().count(), new.chars().count());
    let same_end = old.chars().rev().zip(new.chars().rev()).take_while(|(a, b)| a == b).count().min(old_len.min(new_len) - same_start);
    if offset <= same_start {
        offset
    } else if offset >= old_len - same_end {
        offset + new_len - old_len
    } else {
        offset.min(new_len - same_end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_starts_once_after_the_typing_pauses() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut settled = Settled::default();
        assert!(!settled.check("", SEARCH_PAUSE, at(0)), "nothing typed yet");
        assert!(!settled.check("ne", SEARCH_PAUSE, at(100)));
        assert!(!settled.check("need", SEARCH_PAUSE, at(350)), "still typing");
        assert!(!settled.check("need", SEARCH_PAUSE, at(600)));
        assert!(settled.check("need", SEARCH_PAUSE, at(660)));
        assert!(!settled.check("need", SEARCH_PAUSE, at(2000)), "once");
        assert!(!settled.check("", SEARCH_PAUSE, at(2100)));
        assert!(settled.check("", SEARCH_PAUSE, at(2500)), "clearing the box counts too");
    }

    #[test]
    fn the_caret_stays_on_its_text_when_a_file_is_re_read() {
        assert_eq!(moved_offset("a\nb\nc", "a\nNEW\nb\nc", 0), 0);
        assert_eq!(moved_offset("a\nb\nc", "a\nNEW\nb\nc", 4), 8, "a line added above");
        assert_eq!(moved_offset("a\nNEW\nb", "a\nb", 7), 3, "a line removed above");
        assert_eq!(moved_offset("one two", "one 2", 5), 5);
        assert_eq!(moved_offset("same", "same", 2), 2);
        assert_eq!(moved_offset("aaa", "aa", 3), 2);
        assert_eq!(moved_offset("text", "", 3), 0);
        assert_eq!(moved_offset("", "é", 0), 0);
    }
}
