//! Notices files and folders changed by other programs. A thread looks at the date and size of the few that matter
//! (open files, unfolded folders) about once a second: cheap, and it works on every drive, network ones included.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

const EVERY: Duration = Duration::from_millis(1000);

/// The date and size of a file. A folder's date changes when something is added to it, removed or renamed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

/// None when there is nothing at `path`.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp { modified: meta.modified().ok(), len: if meta.is_dir() { 0 } else { meta.len() } })
}

/// What `paths` look like now compared with the last look, kept in `known`. One seen for the first time is not a change.
fn look(known: &mut HashMap<PathBuf, Option<Stamp>>, paths: Vec<PathBuf>) -> Vec<(PathBuf, Option<Stamp>)> {
    let now: HashMap<PathBuf, Option<Stamp>> = paths.into_iter().map(|p| (p.clone(), stamp(&p))).collect();
    let changed = now.iter().filter(|(p, s)| known.get(*p).is_some_and(|old| old != *s)).map(|(p, s)| (p.clone(), *s)).collect();
    *known = now;
    changed
}

pub struct DiskWatch {
    ask: Sender<Vec<PathBuf>>,
    answers: Receiver<Vec<(PathBuf, Option<Stamp>)>>,
    waiting: bool,
    asked: Option<Instant>,
}

impl Default for DiskWatch {
    fn default() -> Self {
        let (ask, questions) = mpsc::channel::<Vec<PathBuf>>();
        let (answer, answers) = mpsc::channel();
        std::thread::spawn(move || {
            let mut known = HashMap::new();
            for paths in questions {
                if answer.send(look(&mut known, paths)).is_err() {
                    break;
                }
            }
        });
        Self { ask, answers, waiting: false, asked: None }
    }
}

impl DiskWatch {
    /// What changed since the last look. Call often: it never waits, and looks at `paths` once a second.
    pub fn poll(&mut self, paths: impl FnOnce() -> Vec<PathBuf>) -> Vec<(PathBuf, Option<Stamp>)> {
        let changed = match self.answers.try_recv() {
            Ok(changed) => {
                self.waiting = false;
                changed
            }
            Err(_) => Vec::new(),
        };
        if !self.waiting && self.asked.is_none_or(|at| at.elapsed() >= EVERY) {
            self.waiting = self.ask.send(paths()).is_ok();
            self.asked = Some(Instant::now());
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_file_a_new_entry_and_a_deleted_file_are_noticed_once() {
        let dir = std::env::temp_dir().join(format!("forge-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "one").unwrap();
        let mut known = HashMap::new();
        let paths = || vec![dir.clone(), file.clone()];
        assert_eq!(look(&mut known, paths()), vec![], "the first look only remembers");
        assert_eq!(look(&mut known, paths()), vec![]);

        std::fs::write(&file, "three").unwrap();
        assert_eq!(look(&mut known, paths()), vec![(file.clone(), stamp(&file))], "a file's text is not a change of its folder");
        assert_eq!(look(&mut known, paths()), vec![], "told once");

        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(dir.join("b.txt"), "").unwrap();
        assert_eq!(look(&mut known, paths()).iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), vec![dir.clone()]);

        std::fs::remove_file(&file).unwrap();
        assert!(look(&mut known, paths()).contains(&(file.clone(), None)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
