//! The test explorer: a bottom-panel view listing the project's tests (Rust and Python), running them through
//! `cargo test` / `pytest` on a background thread and showing each result with the run's output.

use std::ops::Range;
use std::sync::mpsc::{Receiver, TryRecvError};

use forge_core::testing::{self, Framework, RunPlan, Status, TestItem};
use gpui::{div, prelude::*, rems, rgb, uniform_list, AnyElement, Context, UniformListScrollHandle};

use crate::controls::Control;
use crate::workspace::{PanelView, Workspace};

const MAX_FILES: usize = 20_000;
const MAX_OUTPUT_LINES: usize = 600;

struct Run {
    framework: Framework,
    /// Ids of the tests being run (empty: all of that framework).
    ids: Vec<String>,
    rx: Receiver<(Framework, Result<String, String>)>,
}

pub(crate) struct TestExplorer {
    pub items: Vec<TestItem>,
    pub selected: Option<usize>,
    pub output: String,
    pub scroll: UniformListScrollHandle,
    discovering: Option<Receiver<Vec<TestItem>>>,
    runs: Vec<Run>,
    pub discovered: bool,
}

impl Default for TestExplorer {
    fn default() -> Self {
        Self { items: Vec::new(), selected: None, output: String::new(), scroll: UniformListScrollHandle::new(), discovering: None, runs: Vec::new(), discovered: false }
    }
}

/// Run a plan to the end on this thread: its output (both streams), or why it could not start.
fn execute(plan: &RunPlan) -> Result<String, String> {
    let out = std::process::Command::new(&plan.program).args(&plan.args).current_dir(&plan.cwd).env("CARGO_TERM_COLOR", "never").output().map_err(|e| format!("could not run {}: {e}", plan.program))?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
}

impl Workspace {
    pub fn show_test_explorer(&mut self) {
        self.panel_visible = true;
        self.panel_view = PanelView::Tests;
        if !self.test_explorer.discovered {
            self.refresh_tests();
        }
    }

    pub fn refresh_tests(&mut self) {
        if self.test_explorer.discovering.is_some() {
            return;
        }
        let root = self.root().to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(testing::discover(&root, MAX_FILES));
        });
        self.test_explorer.discovering = Some(rx);
        self.test_explorer.discovered = true;
        self.set_status("Looking for tests...");
    }

    fn python_program() -> String {
        forge_lsp::find_executable("python3").or_else(|| forge_lsp::find_executable("python")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "python3".to_owned())
    }

    /// Run the tests at these indexes (an empty list: everything).
    pub fn run_tests(&mut self, which: &[usize]) {
        self.show_test_explorer();
        let root = self.root().to_path_buf();
        for framework in [Framework::Rust, Framework::Python] {
            let picked: Vec<usize> = if which.is_empty() { self.test_explorer.items.iter().enumerate().filter(|(_, i)| i.framework == framework).map(|(n, _)| n).collect() } else { which.iter().copied().filter(|n| self.test_explorer.items.get(*n).is_some_and(|i| i.framework == framework)).collect() };
            if picked.is_empty() || self.test_explorer.runs.iter().any(|r| r.framework == framework) {
                continue;
            }
            for n in &picked {
                self.test_explorer.items[*n].status = Status::Running;
            }
            let items: Vec<&TestItem> = picked.iter().map(|n| &self.test_explorer.items[*n]).collect();
            let plan = testing::plan(framework, if which.is_empty() { &[] } else { &items }, &root, &Self::python_program());
            let ids: Vec<String> = if which.is_empty() { Vec::new() } else { items.iter().map(|i| i.id.clone()).collect() };
            let label = plan.program_label();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send((framework, execute(&plan)));
            });
            self.test_explorer.output = format!("Running {} {}...\n", label, if ids.is_empty() { "all tests".to_owned() } else { format!("{} test(s)", ids.len()) });
            self.test_explorer.runs.push(Run { framework, ids, rx });
        }
        if self.test_explorer.runs.is_empty() {
            self.set_status("No tests to run");
        } else {
            self.set_status("Running tests...");
        }
    }

    pub fn run_all_tests(&mut self) {
        self.run_tests(&[]);
    }

    pub fn run_selected_test(&mut self) {
        match self.test_explorer.selected {
            Some(n) => self.run_tests(&[n]),
            None => self.set_status("Click a test in the Tests panel first"),
        }
    }

    pub fn run_tests_in_file(&mut self) {
        let Some(path) = self.active_doc().map(|d| d.path.clone()) else { return };
        if !self.test_explorer.discovered {
            self.refresh_tests();
            return self.set_status("Looking for tests: run this again in a moment");
        }
        let which: Vec<usize> = self.test_explorer.items.iter().enumerate().filter(|(_, i)| crate::workspace::same_path(&i.file, &path)).map(|(n, _)| n).collect();
        if which.is_empty() {
            return self.set_status("No tests found in this file");
        }
        self.run_tests(&which);
    }

    pub fn run_test_at_cursor(&mut self) {
        let Some((path, line)) = self.active_doc().zip(self.active_view()).map(|(d, v)| (d.path.clone(), d.buffer.offset_to_point(v.selections.primary().head).0)) else { return };
        let best = self.test_explorer.items.iter().enumerate().filter(|(_, i)| crate::workspace::same_path(&i.file, &path) && i.line <= line).max_by_key(|(_, i)| i.line).map(|(n, _)| n);
        match best {
            Some(n) => {
                self.test_explorer.selected = Some(n);
                self.run_tests(&[n]);
            }
            None => self.set_status("No test at the cursor (open Tests to refresh the list)"),
        }
    }

    /// Pick up finished discovery and runs. True when something changed on screen.
    pub fn poll_tests(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.test_explorer.discovering {
            match rx.try_recv() {
                Ok(items) => {
                    let n = items.len();
                    self.test_explorer.items = items;
                    self.test_explorer.selected = None;
                    self.test_explorer.discovering = None;
                    self.set_status(format!("{n} tests found"));
                    changed = true;
                }
                Err(TryRecvError::Disconnected) => {
                    self.test_explorer.discovering = None;
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let mut done = Vec::new();
        for (ix, run) in self.test_explorer.runs.iter().enumerate() {
            match run.rx.try_recv() {
                Ok(outcome) => done.push((ix, Some(outcome))),
                Err(TryRecvError::Disconnected) => done.push((ix, None)),
                Err(TryRecvError::Empty) => {}
            }
        }
        for (ix, outcome) in done.into_iter().rev() {
            let run = self.test_explorer.runs.remove(ix);
            changed = true;
            let ex = &mut self.test_explorer;
            for item in ex.items.iter_mut().filter(|i| i.framework == run.framework && i.status == Status::Running && (run.ids.is_empty() || run.ids.contains(&i.id))) {
                item.status = Status::NotRun;
            }
            match outcome {
                Some((framework, Ok(text))) => {
                    let results = testing::parse_results(framework, &text);
                    let n = testing::apply_results(&mut ex.items, framework, &results);
                    let failed = ex.items.iter().filter(|i| i.framework == framework && i.status == Status::Failed).count();
                    let lines: Vec<&str> = text.lines().collect();
                    ex.output = lines[lines.len().saturating_sub(MAX_OUTPUT_LINES)..].join("\n");
                    let msg = if results.is_empty() { "The test run produced no results: see the output in the Tests panel".to_owned() } else { format!("Tests: {n} results, {failed} failed") };
                    self.set_status(msg);
                }
                Some((_, Err(e))) => {
                    ex.output = e.clone();
                    self.fail(e);
                }
                None => ex.output = "The test run stopped unexpectedly".to_owned(),
            }
        }
        changed
    }

    pub fn render_tests(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let ex = &self.test_explorer;
        let busy = ex.discovering.is_some() || !ex.runs.is_empty();
        let passed = ex.items.iter().filter(|i| i.status == Status::Passed).count();
        let failed = ex.items.iter().filter(|i| i.status == Status::Failed).count();
        let button = |id: &'static str, label: &'static str, cx: &mut Context<Self>, f: fn(&mut Workspace)| {
            div().id(id).px_2().h(rems(1.5)).flex().items_center().rounded_sm().cursor_pointer().text_xs().text_color(rgb(t.text)).hover(|s| s.bg(rgb(t.border))).control(&self.stop()).on_click(cx.listener(move |this, _, _, cx| {
                f(this);
                cx.notify();
            })).child(label)
        };
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .h(rems(1.75))
            .child(button("tests-run-all", "Run All", cx, Workspace::run_all_tests))
            .child(button("tests-run-sel", "Run Selected", cx, Workspace::run_selected_test))
            .child(button("tests-refresh", "Refresh", cx, Workspace::refresh_tests))
            .child(div().flex_1())
            .child(div().text_xs().text_color(rgb(t.dim)).child(if busy { "Working...".to_owned() } else { format!("{} tests: {passed} passed, {failed} failed", ex.items.len()) }));
        let list: AnyElement = if ex.items.is_empty() {
            let (title, hint) = if busy { ("Looking for tests...", "") } else { ("No tests found", "Rust tests (#[test]) and Python tests (test_*) in this folder are listed here.") };
            self.empty_panel(crate::codicons::BEAKER, title, hint, None, cx)
        } else {
            uniform_list(
                "tests-list",
                ex.items.len(),
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    let t = this.theme.clone();
                    range
                        .map(|ix| {
                            let item = &this.test_explorer.items[ix];
                            let (icon, color) = match item.status {
                                Status::NotRun => (crate::codicons::CIRCLE_FILLED, t.border),
                                Status::Running => (crate::codicons::SYNC, t.info),
                                Status::Passed => (crate::codicons::CHECK, 0x4ec9b0),
                                Status::Failed => (crate::codicons::ERROR, t.error),
                                Status::Skipped => (crate::codicons::CLOSE, t.dim),
                            };
                            let (file, line) = (item.file.clone(), item.line);
                            let rel = item.file.strip_prefix(this.root()).unwrap_or(&item.file).to_string_lossy().replace('\\', "/");
                            div()
                                .id(("test", ix))
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .h(rems(1.375))
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .when(this.test_explorer.selected == Some(ix), |d| d.bg(rgb(t.selection)))
                                .hover(|s| s.bg(rgb(t.tab_active)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.test_explorer.selected = Some(ix);
                                    this.open_file(&file, Some((line, 0)), cx);
                                }))
                                .child(crate::icons::glyph(icon, 0.75, color))
                                .child(crate::icons::label(item.name.clone()))
                                .child(div().flex_none().text_color(rgb(t.dim)).text_xs().child(format!("{rel}:{}", item.line + 1)))
                        })
                        .collect()
                }),
            )
            .track_scroll(ex.scroll.clone())
            .size_full()
            .into_any_element()
        };
        let output = div().id("tests-output").font_family(self.code_font.clone()).flex_1().min_w_0().h_full().overflow_y_scroll().p_2().text_xs().text_color(rgb(t.dim)).whitespace_nowrap().children(ex.output.lines().map(|l| div().child(l.to_owned())).collect::<Vec<_>>());
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(div().flex().flex_row().flex_1().min_h_0().child(div().w(rems(30.0)).flex_none().h_full().border_r_1().border_color(rgb(t.border)).child(list)).child(output))
            .into_any_element()
    }
}

trait PlanLabel {
    fn program_label(&self) -> String;
}

impl PlanLabel for RunPlan {
    fn program_label(&self) -> String {
        std::path::Path::new(&self.program).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.program.clone())
    }
}
