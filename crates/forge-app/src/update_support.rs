//! Help > Check for Updates: asks GitHub, offers the new version, downloads it and hands over to its setup.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use forge_core::update::{self, Update};
use gpui::Context;

use crate::workspace::{Item, ItemAction, OverlayKind, Workspace};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the background work found out.
enum Event {
    Checked(Result<Option<Update>, String>),
    Downloaded(Update, Result<PathBuf, String>),
}

#[derive(Default)]
pub(crate) struct Updater {
    /// A check or a download that is under way.
    rx: Option<Receiver<Event>>,
    /// Downloaded and verified, waiting for the restart.
    ready: Option<(Update, PathBuf)>,
}

/// A button of the update dialogs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum UpdateAnswer {
    Download(Update),
    /// Read about the release; the question stays.
    WhatsNew(Update),
    /// Get it by hand from the release's page.
    Page(String),
    Install,
    Later,
}

/// Whether this copy can be replaced by running the setup.
fn can_install(update: &Update) -> bool {
    update.setup.is_some() && std::env::current_exe().is_ok_and(|exe| update::installed_by_setup(&exe))
}

impl Workspace {
    pub(crate) fn check_for_updates(&mut self) {
        if let Some(how) = &forge_core::distribution::get().updates {
            self.notices.push(crate::notices::NoticeKind::Info, format!("This is Bracer {VERSION}. {how}"));
        } else if let Some((update, _)) = &self.updater.ready {
            let kind = OverlayKind::UpdateReady(update.clone());
            self.open_overlay(kind, "");
        } else if self.updater.rx.is_some() {
            self.set_status("Already checking for or downloading an update");
        } else {
            self.set_status("Checking for updates...");
            self.update_job(|| Event::Checked(update::check(VERSION)));
        }
    }

    fn update_job(&mut self, job: impl FnOnce() -> Event + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
        self.updater.rx = Some(rx);
    }

    /// Pick up a finished check or download. The answer waits while another box is open.
    pub(crate) fn poll_update(&mut self) -> bool {
        if self.overlay.is_some() {
            return false;
        }
        let Some(rx) = &self.updater.rx else { return false };
        let event = match rx.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Event::Checked(Err("the check stopped unexpectedly".to_owned())),
        };
        self.updater.rx = None;
        match event {
            Event::Checked(Ok(None)) => self.set_status(format!("Bracer {VERSION} is the latest version")),
            Event::Checked(Ok(Some(update))) => {
                self.set_status(format!("Bracer {} is available", update.version));
                self.open_overlay(OverlayKind::UpdateAvailable(update), "");
            }
            Event::Checked(Err(error)) => self.fail(format!("Could not check for updates: {error}")),
            Event::Downloaded(update, Ok(file)) => {
                self.set_status(format!("Bracer {} is ready to install", update.version));
                self.updater.ready = Some((update.clone(), file));
                self.open_overlay(OverlayKind::UpdateReady(update), "");
            }
            Event::Downloaded(_, Err(error)) => self.fail(format!("Could not download the update: {error}")),
        }
        true
    }

    /// The buttons of the update dialogs, the default first.
    pub(crate) fn update_items(kind: &OverlayKind) -> Vec<Item> {
        let item = |label: &str, answer| Item { label: label.to_owned(), detail: String::new(), positions: Vec::new(), action: ItemAction::Update(answer) };
        match kind {
            OverlayKind::UpdateAvailable(update) if can_install(update) => {
                vec![item("Download", UpdateAnswer::Download(update.clone())), item("What's New", UpdateAnswer::WhatsNew(update.clone())), item("Later", UpdateAnswer::Later)]
            }
            OverlayKind::UpdateAvailable(update) => vec![item("Open Download Page", UpdateAnswer::Page(update.page.clone())), item("Later", UpdateAnswer::Later)],
            OverlayKind::UpdateReady(_) => vec![item("Restart and Update", UpdateAnswer::Install), item("Later", UpdateAnswer::Later)],
            _ => Vec::new(),
        }
    }

    /// The heading and explanation of an update dialog.
    pub(crate) fn update_text(kind: &OverlayKind) -> Option<(String, String)> {
        match kind {
            OverlayKind::UpdateAvailable(update) => Some((
                format!("Bracer {} is available", update.version),
                if can_install(update) {
                    format!("You have {VERSION}. You can keep working while it downloads.")
                } else if cfg!(windows) && update.setup.is_none() {
                    format!("You have {VERSION}. This release has no setup that Bracer can verify, so download it from the release page.")
                } else {
                    format!("You have {VERSION}. This copy was not installed by the Bracer setup, so download the new version yourself.")
                },
            )),
            OverlayKind::UpdateReady(update) => {
                Some((format!("Bracer {} is ready to install", update.version), "Bracer closes, updates and opens again. Unsaved edits are kept. Running terminals and tasks are stopped, in every Bracer window.".to_owned()))
            }
            _ => None,
        }
    }

    pub(crate) fn answer_update(&mut self, answer: UpdateAnswer, cx: &mut Context<Self>) {
        match answer {
            UpdateAnswer::Later => {}
            UpdateAnswer::Page(page) => cx.open_url(&page),
            UpdateAnswer::WhatsNew(update) => {
                cx.open_url(&update.page);
                self.open_overlay(OverlayKind::UpdateAvailable(update), "");
            }
            UpdateAnswer::Download(update) => {
                self.set_status(format!("Downloading Bracer {}...", update.version));
                let dir = forge_core::settings::config_dir().join("update");
                self.update_job(move || {
                    let result = update::download(&update, &dir);
                    Event::Downloaded(update, result)
                });
            }
            UpdateAnswer::Install => self.install_update(cx),
        }
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some((update, file)) = self.updater.ready.clone() else { return };
        // The setup closes this window whatever is in it, so everything unsaved must be on disk first.
        if let Err(name) = self.back_up_everything() {
            self.warn(format!("Save {name} first: its unsaved changes could not be backed up"));
            return;
        }
        self.save_session(true);
        match update::start(&update, &file) {
            Ok(()) => cx.quit(),
            Err(error) => {
                self.updater.ready = None;
                self.fail(format!("Could not update: {error}"));
            }
        }
    }
}
