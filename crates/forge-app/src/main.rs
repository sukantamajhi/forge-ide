// Release builds are a GUI program: launching from Explorer ("Open with Bracer") must not flash a console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod command_impl;
mod completion;
mod context_menu;
mod controls;
mod debug_support;
mod disk_support;
mod tasks_support;
mod tests_support;
mod git_support;
mod input_handling;
mod lsp;
mod markdown_view;
mod minimap;
mod motion;
mod notices;
mod render;
mod resize;
mod scroll;
mod host_support;
mod code_colors;
mod codicons;
mod empty_view;
mod icons;
mod markup_support;
mod menu_bar;
mod image_view;
mod hierarchy;
mod peek;
mod prof;
mod questions;
mod product_icons;
mod snippet_support;
mod ext_support;
mod ext_tree;
mod ext_tree_view;
mod ext_view;
mod diff_view;
mod explorer_dnd;
mod conflict_view;
mod csv_view;
mod rebase_view;
mod git_panels;
mod file_icons;
mod server_support;
mod session_support;
mod settings_view;
mod backup_support;
mod inline_hints;
mod language_mode;
mod lsp_extras;
mod outline_view;
mod unified_view;
mod update_support;
mod terminal_mouse;
mod claude_cards;
mod claude_select;
mod claude_view;
mod titlebar;
mod tree;
mod wrap;
mod workspace;

use std::path::PathBuf;

use gpui::{
    prelude::*, px, size, App, Application, Bounds, Focusable, TitlebarOptions, WindowBounds,
    WindowOptions,
};

use workspace::Workspace;

/// On Unix, when the program was started from a terminal, start a copy of itself in its own session with no
/// terminal attached and exit, so the shell prompt returns at once. If that fails, carry on in the foreground.
#[cfg(unix)]
fn detach_from_terminal(args: &[String], foreground: bool) {
    use std::io::IsTerminal;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    // The marker is for this process only: terminals and windows started from Bracer get to decide for themselves.
    let marked = std::env::var_os("FORGE_FOREGROUND").is_some();
    std::env::remove_var("FORGE_FOREGROUND");
    if foreground || marked || !(std::io::stdin().is_terminal() || std::io::stdout().is_terminal()) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    // Relative paths mean the same thing to the copy, which keeps this working directory.
    let spawned = Command::new(exe)
        .args(&args[1..])
        .env("FORGE_FOREGROUND", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    if spawned.is_ok() {
        std::process::exit(0);
    }
}

#[cfg(not(unix))]
fn detach_from_terminal(_args: &[String], _foreground: bool) {}

fn main() {
    prof::mark("process started");
    // Git runs this program to ask for a password or passphrase (see `forge_core::askpass`).
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = forge_core::askpass::run_as_helper(&args) {
        std::process::exit(code);
    }
    // Git runs this program in place of gpg when it signs a commit.
    if let Some(code) = forge_core::gpg_wrap::run_as_gpg(&args) {
        std::process::exit(code);
    }
    // Started from a terminal (`forge .`), hand the window to a detached copy and give the prompt back, like
    // `code .`. `--wait` / `-w` / `--foreground` keeps it attached (for git's editor, for instance).
    let foreground = args.iter().skip(1).any(|a| matches!(a.as_str(), "--wait" | "-w" | "--foreground"));
    detach_from_terminal(&args, foreground);
    let mut named = args.iter().skip(1).filter(|a| !a.starts_with('-')).map(PathBuf::from);
    let first = named.next();
    // More files after the first, as a file manager passes them, open as tabs in the same window.
    let more_files: Vec<PathBuf> = named.map(|p| std::path::absolute(&p).unwrap_or(p)).filter(|p| p.is_file()).collect();
    let target = first
        // With no argument, reopen the folder that was open last time (like VS Code), if it still exists.
        .or_else(|| forge_core::session::SessionStore::load().last_folder.filter(|p| p.is_dir()))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    // Language servers need absolute paths (they become `file://` URIs).
    let target = std::path::absolute(&target).unwrap_or(target);
    // `forge some/file.rs` opens the file inside its project folder.
    let (root, initial_file) = if target.is_file() {
        (tree::project_root(&target), Some(target.clone()))
    } else {
        (target, None)
    };

    prof::mark("folder chosen");
    std::thread::spawn(titlebar::left_buttons);
    let application = Application::new().with_assets(ext_tree_view::SvgFiles);
    prof::mark("GPUI created");
    application.run(move |cx: &mut App| {
        prof::mark("application running");
        icons::register_font(cx);
        prof::mark("icon font registered");
        let bounds = Bounds::centered(None, size(px(1200.0), px(800.0)), cx);
        let options = WindowOptions {
            // Always start maximized; the size below is what the window restores to.
            window_bounds: Some(WindowBounds::Maximized(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Bracer".into()), appears_transparent: true, ..Default::default() }),
            // On Linux the dock and taskbar find the icon by this name: it must match bracer.desktop (its file name
            // and StartupWMClass) or the window gets a generic icon.
            app_id: Some("bracer".into()),
            // Bracer draws the title bar itself. Without this, KDE would add a second one, and GPUI would take it that
            // GNOME draws a frame, which it does not, so nothing would resize the window.
            window_decorations: cfg!(target_os = "linux").then_some(gpui::WindowDecorations::Client),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            prof::mark("window opened");
            let workspace = cx.new(|cx| {
                let mut workspace = Workspace::new(root.clone(), initial_file.as_deref(), cx);
                if !more_files.is_empty() {
                    // The file named first ends up in front.
                    for file in more_files.iter().chain(&initial_file) {
                        workspace.open_file(file, None, cx);
                    }
                }
                workspace
            });
            prof::mark("workspace built");
            window.focus(&workspace.focus_handle(cx));
            // The button that had the keyboard is gone: back to the text.
            workspace.update(cx, |_, cx| cx.on_focus_lost(window, |this, window, _| window.focus(&this.focus_handle)).detach());
            workspace
        })
        .expect("failed to open the main window");
        cx.activate(true);
    });
}
