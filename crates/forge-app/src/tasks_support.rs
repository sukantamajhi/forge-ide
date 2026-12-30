//! Tasks: Run Task and Run Build Task, from `.vscode/tasks.json`. The task runs in an integrated terminal tab that
//! stays open when the program ends, so its output can be read.

use forge_core::fuzzy::rank;
use forge_core::tasks::{self, Context, Task};

use crate::workspace::{Item, ItemAction, PanelView, Workspace};

impl Workspace {
    fn load_tasks(&self) -> Result<Vec<Task>, String> {
        let path = self.root().join(".vscode").join("tasks.json");
        let text = std::fs::read_to_string(&path).map_err(|_| "No .vscode/tasks.json in this folder".to_owned())?;
        tasks::parse(&text).map_err(|e| format!("tasks.json: {e}"))
    }

    pub(crate) fn task_items(&self, note: &mut Option<String>, query: &str) -> Vec<Item> {
        let list = match self.load_tasks() {
            Ok(l) if l.is_empty() => {
                *note = Some("tasks.json has no tasks".to_owned());
                return Vec::new();
            }
            Ok(l) => l,
            Err(e) => {
                *note = Some(e);
                return Vec::new();
            }
        };
        let labels: Vec<&str> = list.iter().map(|t| t.label.as_str()).collect();
        rank(query, &labels, 60)
            .into_iter()
            .map(|(i, m)| {
                let t = &list[i];
                let detail = std::iter::once(t.command.as_str()).chain(t.args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
                Item { label: t.label.clone(), detail, positions: m.positions, action: ItemAction::RunTask(t.label.clone()) }
            })
            .collect()
    }

    pub fn run_build_task(&mut self) {
        match self.load_tasks() {
            Ok(list) => match tasks::default_build(&list).map(|t| t.label.clone()) {
                Some(label) => self.run_task(&label),
                None => self.set_status("No build task: give a task \"group\": \"build\" in tasks.json (or use Tasks: Run Task)"),
            },
            Err(e) => self.set_status(e),
        }
    }

    pub fn run_task(&mut self, label: &str) {
        let list = match self.load_tasks() {
            Ok(l) => l,
            Err(e) => return self.set_status(e),
        };
        let chain = match tasks::chain(&list, label) {
            Ok(c) => c,
            Err(e) => return self.set_status(e),
        };
        let file = self.active_doc().map(|d| d.path.clone());
        let root = self.root().to_path_buf();
        let cx = Context { workspace: &root, file: file.as_deref() };
        let Some((program, args, cwd)) = tasks::invocation(&chain, &cx) else { return };
        match forge_core::terminal::Terminal::spawn(&program, &args, &cwd, 12, 100) {
            Ok(mut terminal) => {
                terminal.keep_when_dead = true;
                self.terminals.retain(|t| !t.keep_when_dead);
                self.terminals.push(terminal);
                self.active_terminal = self.terminals.len() - 1;
                self.panel_visible = true;
                self.panel_view = PanelView::Terminal;
                self.set_status(format!("Running task {label}"));
            }
            Err(e) => self.set_status(format!("Task {label} could not start: {e:#}")),
        }
    }
}
