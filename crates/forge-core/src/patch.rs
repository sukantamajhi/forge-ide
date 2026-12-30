//! A unified diff of one file as hunks and lines, for side-by-side display and for staging a
//! hunk or chosen lines: the pieces are written back out as small patches `git apply` takes.

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Add,
    Del,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
    /// The file has no newline after this line (`\ No newline at end of file`).
    pub no_newline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// The `@@ -a,b +c,d @@ context` line.
    pub header: String,
    pub old_start: usize,
    pub new_start: usize,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    /// `diff --git`, `index`, `---` and `+++` lines, kept as git wrote them.
    pub header: Vec<String>,
    pub hunks: Vec<Hunk>,
}

/// One cell of a side-by-side row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// Line number in that version of the file.
    pub number: usize,
    pub text: String,
    pub kind: LineKind,
    /// Index into the hunk's `lines`, which is what line selection refers to.
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideRow {
    pub hunk: usize,
    pub left: Option<Cell>,
    pub right: Option<Cell>,
}

fn parse_range(spec: &str) -> usize {
    // "-12,3" or "+12": the first number is where the hunk starts.
    spec.trim_start_matches(['-', '+']).split(',').next().and_then(|n| n.parse().ok()).unwrap_or(1)
}

/// Parse the diff of a single file. `None` when it has no hunks (binary, empty, "No changes.").
pub fn parse(diff: &str) -> Option<Patch> {
    let mut patch = Patch::default();
    let mut current: Option<Hunk> = None;
    for raw in diff.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("@@") {
            if let Some(h) = current.take() {
                patch.hunks.push(h);
            }
            let mut parts = line.split(' ');
            parts.next();
            let old_start = parts.next().map_or(1, parse_range);
            let new_start = parts.next().map_or(1, parse_range);
            current = Some(Hunk { header: line.to_owned(), old_start, new_start, lines: Vec::new() });
            continue;
        }
        match current.as_mut() {
            None => {
                if !line.is_empty() {
                    patch.header.push(line.to_owned());
                }
            }
            Some(hunk) => {
                if line.starts_with('\\') {
                    if let Some(last) = hunk.lines.last_mut() {
                        last.no_newline = true;
                    }
                // A file with Windows line endings has a `\r` at the end of each content line in the diff. It stays
                // in `text`, so the patches written back out still match the file.
                } else if let Some(text) = raw.strip_prefix('+') {
                    hunk.lines.push(DiffLine { kind: LineKind::Add, text: text.to_owned(), no_newline: false });
                } else if let Some(text) = raw.strip_prefix('-') {
                    hunk.lines.push(DiffLine { kind: LineKind::Del, text: text.to_owned(), no_newline: false });
                } else if let Some(text) = raw.strip_prefix(' ') {
                    hunk.lines.push(DiffLine { kind: LineKind::Context, text: text.to_owned(), no_newline: false });
                } else if line.is_empty() && raw.len() == line.len() {
                    // A trailing empty record after the final newline; a context line is never blank (it has its space).
                }
            }
        }
    }
    if let Some(h) = current.take() {
        patch.hunks.push(h);
    }
    (!patch.hunks.is_empty()).then_some(patch)
}

impl Hunk {
    /// Whether `line` can be chosen: only added and removed lines can.
    pub fn is_change(&self, line: usize) -> bool {
        self.lines.get(line).is_some_and(|l| l.kind != LineKind::Context)
    }

    pub fn change_lines(&self) -> BTreeSet<usize> {
        (0..self.lines.len()).filter(|&i| self.is_change(i)).collect()
    }
}

impl Patch {
    fn write_hunk(out: &mut String, hunk: &Hunk, keep: impl Fn(usize, &DiffLine) -> Keep) {
        let mut body = String::new();
        let (mut old_len, mut new_len) = (0usize, 0usize);
        for (i, line) in hunk.lines.iter().enumerate() {
            let prefix = match keep(i, line) {
                Keep::Drop => continue,
                Keep::Context => {
                    old_len += 1;
                    new_len += 1;
                    ' '
                }
                Keep::Change => match line.kind {
                    LineKind::Add => {
                        new_len += 1;
                        '+'
                    }
                    LineKind::Del => {
                        old_len += 1;
                        '-'
                    }
                    LineKind::Context => {
                        old_len += 1;
                        new_len += 1;
                        ' '
                    }
                },
            };
            body.push(prefix);
            body.push_str(&line.text);
            body.push('\n');
            if line.no_newline {
                body.push_str("\\ No newline at end of file\n");
            }
        }
        // git recounts from the body (`--recount`), so only the start matters here.
        let context = hunk.header.split("@@").nth(2).unwrap_or("").trim_end();
        out.push_str(&format!("@@ -{},{} +{},{} @@{}\n", hunk.old_start, old_len, hunk.old_start, new_len, context));
        out.push_str(&body);
    }

    fn header_text(&self) -> String {
        self.header.iter().map(|l| format!("{l}\n")).collect()
    }

    /// The patch for the whole of hunk `h`.
    pub fn hunk_patch(&self, h: usize) -> Option<String> {
        let hunk = self.hunks.get(h)?;
        let mut out = self.header_text();
        Self::write_hunk(&mut out, hunk, |_, _| Keep::Change);
        Some(out)
    }

    /// The patch for just `selected` lines of hunk `h`. `reverse` is for patches applied backwards
    /// (unstaging, discarding): there the lines left alone are the ones git must still find in place,
    /// so unselected additions stay as context and unselected removals drop out, the other way
    /// round from staging.
    pub fn lines_patch(&self, h: usize, selected: &BTreeSet<usize>, reverse: bool) -> Option<String> {
        let hunk = self.hunks.get(h)?;
        if !selected.iter().any(|&i| hunk.is_change(i)) {
            return None;
        }
        let mut out = self.header_text();
        Self::write_hunk(&mut out, hunk, |i, line| match line.kind {
            LineKind::Context => Keep::Context,
            _ if selected.contains(&i) => Keep::Change,
            LineKind::Add => if reverse { Keep::Context } else { Keep::Drop },
            LineKind::Del => if reverse { Keep::Drop } else { Keep::Context },
        });
        Some(out)
    }

    /// For the diff of a new file (one hunk, all additions): the file's text made of just the `selected` lines.
    /// `crlf` gives the lines Windows endings. The last line has no newline when the diff says so.
    pub fn new_file_text(&self, selected: &BTreeSet<usize>, crlf: bool) -> Option<String> {
        let hunk = self.hunks.first()?;
        let eol = if crlf { "\r\n" } else { "\n" };
        let mut text = String::new();
        for (i, line) in hunk.lines.iter().enumerate() {
            if line.kind != LineKind::Add || !selected.contains(&i) {
                continue;
            }
            text.push_str(line.text.trim_end_matches('\r'));
            if !line.no_newline {
                text.push_str(eol);
            }
        }
        (!text.is_empty()).then_some(text)
    }

    /// Rows for a two-column view: removed and added runs are laid side by side, context on both.
    pub fn side_by_side(&self) -> Vec<SideRow> {
        let mut rows = Vec::new();
        for (h, hunk) in self.hunks.iter().enumerate() {
            let (mut old_no, mut new_no) = (hunk.old_start, hunk.new_start);
            let mut i = 0;
            while i < hunk.lines.len() {
                let line = &hunk.lines[i];
                if line.kind == LineKind::Context {
                    let cell = |number| Cell { number, text: line.text.clone(), kind: LineKind::Context, line: i };
                    rows.push(SideRow { hunk: h, left: Some(cell(old_no)), right: Some(cell(new_no)) });
                    old_no += 1;
                    new_no += 1;
                    i += 1;
                    continue;
                }
                let dels_end = (i..hunk.lines.len()).find(|&j| hunk.lines[j].kind != LineKind::Del).unwrap_or(hunk.lines.len());
                let adds_end = (dels_end..hunk.lines.len()).find(|&j| hunk.lines[j].kind != LineKind::Add).unwrap_or(hunk.lines.len());
                let (dels, adds) = (i..dels_end, dels_end..adds_end);
                for k in 0..dels.len().max(adds.len()) {
                    let left = dels.clone().nth(k).map(|j| Cell { number: old_no + k, text: hunk.lines[j].text.clone(), kind: LineKind::Del, line: j });
                    let right = adds.clone().nth(k).map(|j| Cell { number: new_no + k, text: hunk.lines[j].text.clone(), kind: LineKind::Add, line: j });
                    rows.push(SideRow { hunk: h, left, right });
                }
                old_no += dels.len();
                new_no += adds.len();
                // An added run that directly follows context (no removals) ends here too.
                i = adds_end.max(dels_end).max(i + 1);
            }
        }
        rows
    }
}

/// The two versions of the file that `rows` (all of a patch, side by side) are taken from, line by line: the old one and
/// the new one. `file` is the new version if it is at hand. When it is not, or is no longer what the patch was made
/// from, only the lines in the patch are known and the others are empty.
pub fn whole_sides(rows: &[SideRow], file: Option<&str>) -> [Vec<String>; 2] {
    let plain = |s: &str| s.trim_end_matches('\r').to_owned();
    let left: Vec<&Cell> = rows.iter().filter_map(|r| r.left.as_ref()).collect();
    let right: Vec<&Cell> = rows.iter().filter_map(|r| r.right.as_ref()).collect();
    let agrees = |lines: &[String], cells: &[&Cell]| cells.iter().all(|c| c.number.checked_sub(1).and_then(|i| lines.get(i)).is_some_and(|l| *l == plain(&c.text)));
    if let Some(new) = file.map(|f| f.split('\n').map(plain).collect::<Vec<String>>()) {
        // The old version is the new one with the patch taken back.
        let mut old: Vec<String> = Vec::with_capacity(new.len());
        let mut next = 0;
        for row in rows {
            if let Some(c) = &row.left {
                while old.len() + 1 < c.number && next < new.len() {
                    old.push(new[next].clone());
                    next += 1;
                }
                old.push(plain(&c.text));
            }
            if let Some(c) = &row.right {
                while next + 1 < c.number && next < new.len() {
                    old.push(new[next].clone());
                    next += 1;
                }
                next = c.number;
            }
        }
        old.extend(new.iter().skip(next).cloned());
        if agrees(&new, &right) && agrees(&old, &left) {
            return [old, new];
        }
    }
    let known = |cells: &[&Cell]| {
        let mut lines: Vec<String> = Vec::new();
        for c in cells {
            lines.resize(lines.len().max(c.number), String::new());
            if let Some(line) = c.number.checked_sub(1).and_then(|i| lines.get_mut(i)) {
                *line = plain(&c.text);
            }
        }
        lines
    };
    [known(&left), known(&right)]
}

/// What differs between a removed line and the added line beside it, as columns of each. `None` when they have so little
/// in common that all of it is new.
pub fn changed_part(old: &str, new: &str) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let (old, new): (Vec<char>, Vec<char>) = (old.trim_end_matches('\r').chars().collect(), new.trim_end_matches('\r').chars().collect());
    let shorter = old.len().min(new.len());
    let start = (0..shorter).take_while(|&i| old[i] == new[i]).count();
    let end = (0..shorter - start).take_while(|&i| old[old.len() - 1 - i] == new[new.len() - 1 - i]).count();
    let written = |line: &[char]| line.iter().filter(|c| !c.is_whitespace()).count();
    let same = written(&new[..start]) + written(&new[new.len() - end..]);
    (same * 3 >= written(&old).max(written(&new)) && same > 0).then(|| (start..old.len() - end, start..new.len() - end))
}

/// A line of the file in a diff that is shown as git wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnifiedLine {
    /// Which of the files of the diff it is in.
    pub file: usize,
    pub kind: LineKind,
    /// Its number in the version of the file it is in: the old one if it was removed, else the new one.
    pub number: usize,
    /// For a changed line, the columns that differ from the line it replaced (or that replaced it).
    pub changed: Option<std::ops::Range<usize>>,
}

/// What each line of a diff is, a commit with its message and any number of files included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unified {
    pub files: Vec<String>,
    /// `None` for what is not in a file: the message, and the headers of files and hunks.
    pub lines: Vec<Option<UnifiedLine>>,
}

/// Read a diff line by line. How long a hunk is comes from its header, so a removed line that begins with `-- ` is not
/// mistaken for the header of a file.
pub fn unified<S: AsRef<str>>(lines: &[S]) -> Unified {
    let mut out = Unified::default();
    // The lines still to come in this hunk, and their numbers: of the old version, and of the new one.
    let (mut left, mut number) = ([0usize; 2], [0usize; 2]);
    let mut old_name = String::new();
    let name = |s: &str, side: &str| s.trim_end().trim_matches('"').trim_start_matches(side).to_owned();
    for line in lines {
        let line = line.as_ref();
        if left != [0, 0] {
            let kind = match line.chars().next() {
                Some('+') => Some(LineKind::Add),
                Some('-') => Some(LineKind::Del),
                Some(' ') | None => Some(LineKind::Context),
                // "\ No newline at end of file"
                Some('\\') => {
                    out.lines.push(None);
                    continue;
                }
                Some(_) => None,
            };
            if let Some(kind) = kind {
                let side = usize::from(kind != LineKind::Del);
                out.lines.push(Some(UnifiedLine { file: out.files.len().saturating_sub(1), kind, number: number[side], changed: None }));
                for side in 0..2 {
                    if kind == LineKind::Context || kind == [LineKind::Del, LineKind::Add][side] {
                        left[side] = left[side].saturating_sub(1);
                        number[side] += 1;
                    }
                }
                continue;
            }
            left = [0, 0];
        }
        if line.starts_with("@@ ") {
            for (side, spec) in line.split(' ').skip(1).take(2).enumerate() {
                number[side] = parse_range(spec);
                left[side] = spec.split_once(',').map_or(Some(1), |(_, n)| n.parse().ok()).unwrap_or(0);
            }
        } else if let Some(path) = line.strip_prefix("--- ") {
            old_name = name(path, "a/");
        } else if let Some(path) = line.strip_prefix("+++ ") {
            let new_name = name(path, "b/");
            out.files.push(if new_name == "/dev/null" { std::mem::take(&mut old_name) } else { new_name });
        }
        out.lines.push(None);
    }
    // Lines removed and then added stand for each other, in order.
    let kind_at = |out: &Unified, i: usize| out.lines.get(i).and_then(|l| l.as_ref()).map(|l| l.kind);
    let mut i = 0;
    while i < out.lines.len() {
        let run = |from: usize, kind: LineKind| (from..).take_while(|&j| kind_at(&out, j) == Some(kind)).count();
        let dels = run(i, LineKind::Del);
        let adds = if dels > 0 { run(i + dels, LineKind::Add) } else { 0 };
        for k in 0..dels.min(adds) {
            let (a, b) = (i + k, i + dels + k);
            let text = |j: usize| lines[j].as_ref().get(1..).unwrap_or("");
            if let Some((old, new)) = changed_part(text(a), text(b)) {
                for (at, part) in [(a, old), (b, new)] {
                    if let Some(line) = out.lines[at].as_mut().filter(|_| !part.is_empty()) {
                        line.changed = Some(part);
                    }
                }
            }
        }
        i += (dels + adds).max(1);
    }
    out
}

enum Keep {
    Drop,
    Context,
    Change,
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/f.txt b/f.txt\nindex 111..222 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -1,4 +1,4 @@ fn\n one\n-two\n+TWO\n three\n four\n@@ -10,3 +10,4 @@\n ten\n+ten-and-a-half\n eleven\n twelve\n\\ No newline at end of file\n";

    #[test]
    fn parses_header_hunks_lines_and_the_missing_newline_marker() {
        let p = parse(DIFF).unwrap();
        assert_eq!(p.header.len(), 4);
        assert_eq!(p.hunks.len(), 2);
        assert_eq!((p.hunks[0].old_start, p.hunks[0].new_start), (1, 1));
        assert_eq!(p.hunks[1].old_start, 10);
        assert_eq!(p.hunks[0].lines.iter().map(|l| l.kind).collect::<Vec<_>>(), [LineKind::Context, LineKind::Del, LineKind::Add, LineKind::Context, LineKind::Context]);
        assert!(p.hunks[1].lines.last().unwrap().no_newline);
        assert!(parse("No changes.\n").is_none());
    }

    #[test]
    fn a_commit_is_read_line_by_line_over_its_files() {
        let text = "commit 1234\n\n    - not a removed line\n\ndiff --git a/a.sql b/a.sql\n--- a/a.sql\n+++ b/a.sql\n@@ -3,2 +3,2 @@ x\n--- old = 1\n+-- new = 1\n same\n\\ No newline at end of file\ndiff --git a/gone.rs b/gone.rs\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-fn gone() {}\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let u = unified(&lines);
        assert_eq!(u.lines.len(), lines.len());
        assert_eq!(u.files, ["a.sql", "gone.rs"]);
        let found: Vec<(usize, usize, LineKind, usize)> = u.lines.iter().enumerate().filter_map(|(i, l)| l.as_ref().map(|l| (i, l.file, l.kind, l.number))).collect();
        assert_eq!(found, [(8, 0, LineKind::Del, 3), (9, 0, LineKind::Add, 3), (10, 0, LineKind::Context, 4), (16, 1, LineKind::Del, 1)]);
        assert_eq!(u.lines[8].as_ref().unwrap().changed, Some(3..6));
        assert_eq!(u.lines[16].as_ref().unwrap().changed, None);
        assert_eq!(unified(&["No changes."]).lines, [None]);
    }

    #[test]
    fn a_hunk_patch_keeps_the_header_and_only_that_hunk() {
        let p = parse(DIFF).unwrap();
        let text = p.hunk_patch(1).unwrap();
        assert!(text.starts_with("diff --git a/f.txt b/f.txt\n"));
        assert!(text.contains("@@ -10,3 +10,4 @@"));
        assert!(text.contains("+ten-and-a-half\n"));
        assert!(!text.contains("TWO"));
        assert!(text.ends_with("\\ No newline at end of file\n"));
    }

    #[test]
    fn staging_chosen_lines_leaves_unchosen_removals_as_context_and_drops_unchosen_additions() {
        let p = parse(DIFF).unwrap();
        // Choose only the addition "TWO": "two" stays in the file, so it becomes context.
        let only_add: BTreeSet<usize> = [2].into();
        let text = p.lines_patch(0, &only_add, false).unwrap();
        assert!(text.contains("\n two\n"), "{text}");
        assert!(text.contains("\n+TWO\n"));
        assert!(text.contains("@@ -1,4 +1,5 @@"), "{text}");
        // Choose only the removal: the unchosen addition is dropped.
        let only_del: BTreeSet<usize> = [1].into();
        let text = p.lines_patch(0, &only_del, false).unwrap();
        assert!(text.contains("\n-two\n") && !text.contains("TWO"), "{text}");
        assert!(text.contains("@@ -1,4 +1,3 @@"), "{text}");
        // Reversed (unstaging), the unchosen addition stays as context instead.
        let text = p.lines_patch(0, &only_del, true).unwrap();
        assert!(text.contains("\n TWO\n") && text.contains("\n-two\n"), "{text}");
        assert!(p.lines_patch(0, &BTreeSet::from([0]), false).is_none(), "a context line is not a change");
    }

    #[test]
    fn the_text_of_chosen_new_file_lines_keeps_the_files_line_endings_and_missing_final_newline() {
        let diff = "diff --git a/n b/n\nnew file mode 100644\n--- /dev/null\n+++ b/n\n@@ -0,0 +1,3 @@\n+a\n+b\n+c\n\\ No newline at end of file\n";
        let p = parse(diff).unwrap();
        let all = p.hunks[0].change_lines();
        assert_eq!(p.new_file_text(&all, false).unwrap(), "a\nb\nc");
        assert_eq!(p.new_file_text(&all, true).unwrap(), "a\r\nb\r\nc");
        let first_two = BTreeSet::from([0usize, 1]);
        assert_eq!(p.new_file_text(&first_two, true).unwrap(), "a\r\nb\r\n");
        assert!(p.new_file_text(&BTreeSet::new(), false).is_none());
    }

    #[test]
    fn windows_line_endings_survive_a_round_trip_through_the_parser() {
        let diff = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n one\r\n-two\r\n+TWO\r\n three\r\n";
        let p = parse(diff).unwrap();
        assert_eq!(p.hunks[0].lines[1].text, "two\r", "the carriage return stays with the line");
        let patch = p.hunk_patch(0).unwrap();
        assert!(patch.contains("\n-two\r\n+TWO\r\n"), "{patch:?}");
        assert_eq!(p.side_by_side()[1].left.as_ref().unwrap().text, "two\r");
    }

    #[test]
    fn the_old_version_is_the_new_one_with_the_patch_taken_back() {
        let new = "one\nTWO\nthree\nfour\n5\n6\n7\n8\n9\nten\nten-and-a-half\neleven\ntwelve";
        let old = "one\ntwo\nthree\nfour\n5\n6\n7\n8\n9\nten\neleven\ntwelve";
        let rows = parse(DIFF).unwrap().side_by_side();
        assert_eq!(whole_sides(&rows, Some(new)).map(|s| s.join("\n")), [old, new]);
        assert_eq!(whole_sides(&rows, Some(&new.replace('\n', "\r\n"))).map(|s| s.join("\n")), [old, new]);
        // A removal at the very start, and lines after the last hunk.
        let diff = "--- a/f\n+++ b/f\n@@ -1,3 +1,2 @@\n-gone\n a\n b\n";
        let rows = parse(diff).unwrap().side_by_side();
        assert_eq!(whole_sides(&rows, Some("a\nb\nc")).map(|s| s.join("\n")), ["gone\na\nb\nc", "a\nb\nc"]);
    }

    #[test]
    fn without_the_file_the_patch_gives_the_lines_it_has() {
        let rows = parse(DIFF).unwrap().side_by_side();
        for file in [None, Some("something\nelse")] {
            let [old, new] = whole_sides(&rows, file);
            assert_eq!((old.len(), new.len()), (12, 13));
            assert_eq!((old[1].as_str(), new[1].as_str(), new[10].as_str()), ("two", "TWO", "ten-and-a-half"));
            assert_eq!(old[6], "");
        }
    }

    #[test]
    fn the_changed_part_of_a_line_leaves_out_what_both_have() {
        assert_eq!(changed_part("let a = 1;", "let a = 20;"), Some((8..9, 8..10)));
        assert_eq!(changed_part("call(x)", "call(x, y)"), Some((6..6, 6..9)));
        assert_eq!(changed_part("aa", "aaa"), Some((2..2, 2..3)), "the ends must not overlap");
        assert_eq!(changed_part("    return None;", "    if ready {"), None);
        assert_eq!(changed_part("", ""), None);
    }

    #[test]
    fn side_by_side_pairs_removed_and_added_lines() {
        let p = parse(DIFF).unwrap();
        let rows = p.side_by_side();
        // one / (two | TWO) / three / four, then ten / (- | ten-and-a-half) / eleven / twelve
        assert_eq!(rows.len(), 8);
        assert_eq!(rows[1].left.as_ref().map(|c| (c.number, c.text.as_str())), Some((2, "two")));
        assert_eq!(rows[1].right.as_ref().map(|c| (c.number, c.text.as_str())), Some((2, "TWO")));
        assert_eq!(rows[5].left, None);
        assert_eq!(rows[5].right.as_ref().map(|c| (c.number, c.text.as_str())), Some((11, "ten-and-a-half")));
        assert_eq!(rows[6].left.as_ref().unwrap().number, 11);
        assert_eq!(rows[6].right.as_ref().unwrap().number, 12);
    }
}
