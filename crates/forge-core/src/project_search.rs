//! File listing for Quick Open and text search across the project.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};

use forge_text::search::Finder;
use ignore::WalkBuilder;

/// Directories skipped even when no `.gitignore` names them.
const SKIPPED_DIRS: &[&str] = &[".git", "target", "node_modules"];
/// Files larger than this are not searched.
const MAX_SEARCH_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_HITS: usize = 5_000;
/// The most files read at once. The first read of a file is slow (a virus scanner looks at it, some ms each),
/// and that time is spent waiting, so reading several at once is several times faster.
const MAX_READERS: usize = 8;

/// Every file under `roots`, folder by folder in name order, so results keep their place from one search to the next.
fn walker(roots: &[PathBuf]) -> ignore::Walk {
    let (first, more) = roots.split_first().expect("a workspace has a folder");
    let mut builder = WalkBuilder::new(first);
    for root in more {
        builder.add(root);
    }
    builder
        .sort_by_file_name(|a, b| a.cmp(b))
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| {
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            !(is_dir && entry.file_name().to_str().is_some_and(|n| SKIPPED_DIRS.contains(&n)))
        })
        .build()
}

/// Regular files under `roots`, sorted, honoring `.gitignore`; at most `max`.
pub fn list_files(roots: &[PathBuf], max: usize) -> Vec<PathBuf> {
    if roots.is_empty() {
        return Vec::new();
    }
    let mut files: Vec<PathBuf> = walker(roots)
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
        .take(max)
        .collect();
    files.sort();
    files
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub line: usize,
    /// Char column of the match within the line.
    pub col: usize,
    pub len: usize,
    /// The part of the line to show: at most [`PREVIEW_CHARS`], always containing the start of the match.
    pub preview: String,
    /// How many chars of the line come before `preview`.
    pub preview_start: usize,
}

/// The most of a line kept to show in the results.
const PREVIEW_CHARS: usize = 300;
/// How much of the line is kept before a match that is too far right to show the line from its start.
const PREVIEW_LEAD: usize = 40;

/// Read a file as UTF-8 text, refusing binaries and very large files.
pub fn read_text_file(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    if size > MAX_SEARCH_BYTES {
        return None;
    }
    // The start tells a binary apart, so the rest of a picture or a library is not read at all.
    let mut bytes = Vec::with_capacity(size as usize + 1);
    file.by_ref().take(8000).read_to_end(&mut bytes).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

/// What a replace across files did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReplaceReport {
    pub replaced: usize,
    pub files: usize,
    /// Files left alone because the caller said so (open with unsaved edits).
    pub skipped: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
}

/// `text` with ascending, non-overlapping char-range `edits` applied.
pub fn apply_replacements(text: &str, edits: &[(usize, usize, String)]) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end, replacement) in edits {
        out.extend(&chars[at..*start]);
        out.push_str(replacement);
        at = *end;
    }
    out.extend(&chars[at..]);
    out
}

/// Replace every match of `finder` with `replacement` in `files`. Files for which `skip` is true are
/// reported, not touched. In regex mode `$1` and `${name}` expand to capture groups.
pub fn replace_in_files(finder: &Finder, replacement: &str, files: &[PathBuf], skip: &dyn Fn(&Path) -> bool) -> ReplaceReport {
    let mut report = ReplaceReport::default();
    for path in files {
        if skip(path) {
            report.skipped.push(path.clone());
            continue;
        }
        let Some(text) = read_text_file(path) else { continue };
        let edits = finder.replacements(&text, replacement);
        if edits.is_empty() {
            continue;
        }
        match std::fs::write(path, apply_replacements(&text, &edits)) {
            Ok(()) => {
                report.replaced += edits.len();
                report.files += 1;
            }
            Err(e) => report.failed.push((path.clone(), e.to_string())),
        }
    }
    report
}

/// Matches of `finder` in one text, as hits for `path`; at most [`MAX_HITS`].
pub fn hits_in_text(path: &Path, text: &str, finder: &Finder) -> Vec<Hit> {
    let matches = finder.find_up_to(text, MAX_HITS);
    if matches.is_empty() {
        return Vec::new();
    }
    // Where each line starts, as a char offset and as a byte offset.
    let mut line_starts = vec![(0usize, 0usize)];
    for (i, (byte, c)) in text.char_indices().enumerate() {
        if c == '\n' {
            line_starts.push((i + 1, byte + 1));
        }
    }
    // The previews start further and further on, so the place reached is kept: counting from the start of the
    // line every time is slow when a file is one huge line.
    let (mut at_char, mut at_byte) = (0, 0);
    matches
        .into_iter()
        .map(|m| {
            let line = line_starts.partition_point(|(start, _)| *start <= m.start) - 1;
            let (line_char, line_byte) = line_starts[line];
            let (col, len) = (m.start - line_char, m.end - m.start);
            // A long line is cut around the match, so the result never shows a piece without it.
            let preview_start = if col + len <= PREVIEW_CHARS { 0 } else { col.saturating_sub(PREVIEW_LEAD) };
            let from = line_char + preview_start;
            if at_char < line_char || at_char > from {
                (at_char, at_byte) = (line_char, line_byte);
            }
            at_byte += text[at_byte..].chars().take(from - at_char).map(char::len_utf8).sum::<usize>();
            at_char = from;
            let shown: String = text[at_byte..].chars().take_while(|c| *c != '\n').take(PREVIEW_CHARS).collect();
            let preview = shown.trim_end_matches('\r').to_owned();
            Hit { path: path.to_path_buf(), line, col, len, preview, preview_start }
        })
        .collect()
}

/// Search every file under `roots`, calling `on_batch` with each file's hits, in the order of [`walker`]. Stops at
/// [`MAX_HITS`] or when `cancel` is set. Returns whether the hit limit was reached.
pub fn search(roots: &[PathBuf], finder: &Finder, cancel: &AtomicBool, mut on_batch: impl FnMut(Vec<Hit>)) -> bool {
    if roots.is_empty() {
        return false;
    }
    let files = Mutex::new(walker(roots).filter_map(Result::ok).filter(|e| e.file_type().is_some_and(|t| t.is_file())).enumerate());
    let full = AtomicBool::new(false);
    let readers = std::thread::available_parallelism().map_or(4, usize::from).clamp(2, MAX_READERS);
    let (tx, rx) = mpsc::channel::<(usize, Vec<Hit>)>();
    std::thread::scope(|scope| {
        for _ in 0..readers {
            let (tx, files, full) = (tx.clone(), &files, &full);
            scope.spawn(move || {
                // Each reader has its own copy: a shared pattern makes them wait for one another.
                let finder = finder.clone();
                while !cancel.load(Ordering::Relaxed) && !full.load(Ordering::Relaxed) {
                    let next = files.lock().map(|mut files| files.next());
                    let Ok(Some((ix, entry))) = next else { break };
                    let hits = read_text_file(entry.path()).map(|text| hits_in_text(entry.path(), &text, &finder)).unwrap_or_default();
                    if tx.send((ix, hits)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        // Files finish in any order; each one waits here for those before it.
        let (mut waiting, mut next, mut total) = (BTreeMap::new(), 0, 0);
        for (ix, hits) in rx {
            waiting.insert(ix, hits);
            while let Some(mut hits) = waiting.remove(&next) {
                next += 1;
                if hits.is_empty() || total >= MAX_HITS || cancel.load(Ordering::Relaxed) {
                    continue;
                }
                hits.truncate(MAX_HITS - total);
                total += hits.len();
                on_batch(hits);
                if total >= MAX_HITS {
                    full.store(true, Ordering::Relaxed);
                }
            }
        }
        total >= MAX_HITS
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_text::search::SearchOptions;

    fn project(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("forge-ps-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("target/debug")).unwrap();
        std::fs::create_dir_all(dir.join("generated")).unwrap();
        std::fs::write(dir.join(".gitignore"), "generated/\n").unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn a() {}\nlet needle = 1;\n  needle again\n").unwrap();
        std::fs::write(dir.join("src/b.txt"), "no match here\r\nNEEDLE\r\n").unwrap();
        std::fs::write(dir.join("target/debug/x.rs"), "needle in target").unwrap();
        std::fs::write(dir.join("generated/g.rs"), "needle in ignored dir").unwrap();
        std::fs::write(dir.join("blob.bin"), b"needle\0binary").unwrap();
        std::fs::write(dir.join(".hidden"), "needle in a dotfile").unwrap();
        dir
    }

    fn finder(q: &str) -> Finder {
        Finder::new(q, SearchOptions::default()).unwrap()
    }

    #[test]
    fn lists_files_honoring_gitignore_and_skipping_build_dirs() {
        let root = project("list");
        let names: Vec<String> = list_files(std::slice::from_ref(&root), 100)
            .iter()
            .map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        assert!(names.contains(&"src/a.rs".to_owned()) && names.contains(&".hidden".to_owned()), "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with("target/") || n.starts_with("generated/") || n.starts_with(".git/")), "{names:?}");
        assert_eq!(list_files(std::slice::from_ref(&root), 2).len(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_hits_with_line_column_and_preview_skipping_binaries_and_ignored() {
        let root = project("search");
        let mut hits = Vec::new();
        let capped = search(std::slice::from_ref(&root), &finder("needle"), &AtomicBool::new(false), |batch| hits.extend(batch));
        assert!(!capped);
        let summary: Vec<(String, usize, usize)> = hits
            .iter()
            .map(|h| (h.path.file_name().unwrap().to_string_lossy().into_owned(), h.line, h.col))
            .collect();
        assert_eq!(
            summary,
            vec![
                (".hidden".to_owned(), 0, 0),
                ("a.rs".to_owned(), 1, 4),
                ("a.rs".to_owned(), 2, 2),
                ("b.txt".to_owned(), 1, 0),
            ]
        );
        assert_eq!(hits[1].preview, "let needle = 1;");
        assert_eq!(hits[3].preview, "NEEDLE", "CRLF is trimmed from the preview");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_match_far_along_a_long_line_is_inside_its_preview() {
        let text = format!("short needle\n{}é needle {}", "x".repeat(900), "y".repeat(900));
        let hits = hits_in_text(Path::new("a.txt"), &text, &finder("needle"));
        assert_eq!((hits[0].preview.as_str(), hits[0].preview_start), ("short needle", 0));
        let far = &hits[1];
        assert!(far.preview_start > 0 && far.preview.chars().count() <= PREVIEW_CHARS);
        let shown: String = far.preview.chars().skip(far.col - far.preview_start).take(far.len).collect();
        assert_eq!(shown, "needle");
    }

    #[test]
    fn cancellation_stops_the_walk() {
        let root = project("cancel");
        let mut batches = 0;
        search(std::slice::from_ref(&root), &finder("needle"), &AtomicBool::new(true), |_| batches += 1);
        assert_eq!(batches, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn results_come_in_name_order_from_every_folder_and_stop_at_the_limit() {
        let root = std::env::temp_dir().join(format!("forge-ps-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folders = [root.join("one"), root.join("two")];
        for folder in &folders {
            std::fs::create_dir_all(folder).unwrap();
            for i in 0..100 {
                std::fs::write(folder.join(format!("f{i:03}.txt")), "x needle\n".repeat(1 + i % 7)).unwrap();
            }
        }
        let run = |query: &str| {
            let mut files = Vec::new();
            let mut hits = 0;
            let capped = search(&folders, &finder(query), &AtomicBool::new(false), |batch| {
                assert!(batch.iter().all(|h| h.path == batch[0].path), "one file at a time");
                files.push(batch[0].path.clone());
                hits += batch.len();
            });
            (files, hits, capped)
        };
        let (files, _, capped) = run("needle");
        assert!(!capped && files.len() == 200 && files.is_sorted(), "{files:?}");
        std::fs::write(folders[0].join("f050.txt"), "needle ".repeat(MAX_HITS * 2)).unwrap();
        let (files, hits, capped) = run("needle");
        assert!(capped && hits == MAX_HITS);
        assert_eq!(files.last().unwrap(), &folders[0].join("f050.txt"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn one_huge_line_full_of_matches_is_quick() {
        let text = "é needle ".repeat(200_000);
        let start = std::time::Instant::now();
        let hits = hits_in_text(Path::new("min.js"), &text, &finder("needle"));
        assert!(start.elapsed().as_secs() < 3, "{:?}", start.elapsed());
        assert_eq!(hits.len(), MAX_HITS);
        for h in [&hits[0], &hits[30], &hits[2_500], &hits[MAX_HITS - 1]] {
            assert_eq!(h.preview.chars().skip(h.col - h.preview_start).take(h.len).collect::<String>(), "needle");
        }
    }

    #[test]
    fn multiple_matches_on_one_line_and_unicode_columns() {
        let hits = hits_in_text(Path::new("x"), "é aa aa\nbb", &finder("aa"));
        assert_eq!(hits.iter().map(|h| (h.line, h.col)).collect::<Vec<_>>(), vec![(0, 2), (0, 5)]);
        assert_eq!(hits[0].len, 2);
    }

    #[test]
    fn replace_in_files_rewrites_matches_skips_and_expands_captures() {
        use forge_text::search::SearchOptions;
        let dir = std::env::temp_dir().join(format!("forge-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("c.txt"));
        std::fs::write(&a, "foo bar\r\nfoo\n").unwrap();
        std::fs::write(&b, "foo unsaved\n").unwrap();
        std::fs::write(&c, "nothing here\n").unwrap();

        let finder = Finder::new("foo", SearchOptions::default()).unwrap();
        let skip_b = |p: &Path| p.ends_with("b.txt");
        let report = replace_in_files(&finder, "baz", &[a.clone(), b.clone(), c.clone()], &skip_b);
        assert_eq!((report.replaced, report.files), (2, 1));
        assert_eq!(report.skipped, vec![b.clone()]);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "baz bar\r\nbaz\n", "line endings are preserved");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "foo unsaved\n");

        let regex = Finder::new(r"(\w+) bar", SearchOptions { regex: true, ..Default::default() }).unwrap();
        let report = replace_in_files(&regex, "bar $1", &[a.clone()], &|_| false);
        assert_eq!(report.replaced, 1);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "bar baz\r\nbaz\n");
        assert_eq!(apply_replacements("héllo wörld", &[(1, 2, "e".into()), (7, 8, "o".into())]), "hello world");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
