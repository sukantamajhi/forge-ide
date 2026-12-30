//! Timings for the per-keystroke paths. They are `#[ignore]`d so a normal test run stays fast:
//! `cargo test --release -p forge-core --test bench -- --ignored --nocapture`

use std::time::Instant;

use forge_core::{csv, fuzzy, tags};

fn per_run(label: &str, runs: u32, mut f: impl FnMut()) {
    let start = Instant::now();
    for _ in 0..runs {
        f();
    }
    eprintln!("{label}: {:?}", start.elapsed() / runs);
}

#[test]
#[ignore]
fn word_suggestions_on_a_300k_file() {
    let text = "fn render_line(self, wonderful: usize) -> renderer { let rendering = 1; } ".repeat(4_000);
    per_run(&format!("words_with_prefix, {} chars", text.len()), 20, || {
        std::hint::black_box(fuzzy::words_with_prefix(&text, "ren", 12));
    });
}

#[test]
#[ignore]
fn tag_scan_and_rename_on_a_300k_html_file() {
    let html: Vec<char> = "<div class=\"card\"><p>some text here</p><img src='a.png'><span>x</span></div>\n".repeat(4_000).chars().collect();
    per_run(&format!("tags::scan, {} chars", html.len()), 10, || {
        std::hint::black_box(tags::scan(&html, false));
    });
    // A caret in the middle of text, the usual case while typing in a document.
    let caret = html.len() / 2 + 20;
    per_run("rename_partner with the caret in text", 10, || {
        std::hint::black_box(tags::rename_partner(&html, caret, false));
    });
}

#[test]
#[ignore]
fn csv_parse_100k_rows() {
    let text = "1,\"Person, Jr\",City,13.5,\"said \"\"hi\"\"\",active,2026-10-01,owner1,a;b;c,1,EU,7\n".repeat(100_000);
    per_run(&format!("csv::parse, {} bytes", text.len()), 3, || {
        std::hint::black_box(csv::parse(&text, ','));
    });
}

/// `FORGE_BENCH_DIR` is one or more folders with `;` between them.
#[test]
#[ignore]
fn search_across_a_project() {
    use forge_core::project_search;
    use forge_text::search::{Finder, SearchOptions};
    let folders = std::env::var("FORGE_BENCH_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_owned());
    for folder in folders.split(';') {
        let files = project_search::list_files(&[folder.into()], usize::MAX).len();
        for query in ["zzqxj", "function", "e"] {
            let finder = Finder::new(query, SearchOptions::default()).unwrap();
            for round in 1..=2 {
                let (start, mut first, mut hits) = (Instant::now(), None, 0);
                let capped = project_search::search(&[folder.into()], &finder, &Default::default(), |batch| {
                    first.get_or_insert_with(|| start.elapsed());
                    hits += batch.len();
                });
                eprintln!("{folder} ({files} files) {query:?} #{round}: {:?}, first hit after {first:?}, {hits} hits{}", start.elapsed(), if capped { " (stopped at the limit)" } else { "" });
            }
        }
    }
}

#[test]
#[ignore]
fn quick_open_in_50k_files() {
    use std::path::{Path, PathBuf};
    let root = Path::new("C:/work/project");
    let files: Vec<PathBuf> = (0..50_000).map(|i| root.join(format!("packages/module{}/src/components/view{i}/index.component.tsx", i % 300))).collect();
    let recent: Vec<PathBuf> = files.iter().step_by(2_500).cloned().collect();
    for query in ["", "ind", "view4999", "modcomp"] {
        per_run(&format!("file_entries, {} files, {query:?}", files.len()), 3, || {
            std::hint::black_box(forge_core::quick::file_entries(&files, root, query, &recent, 60));
        });
    }
}
