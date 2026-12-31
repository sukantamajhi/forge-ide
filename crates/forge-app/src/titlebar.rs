//! Colours the window's title bar to match the theme instead of the Windows accent colour. This needs
//! Windows 11; earlier versions ignore the request and keep their own title bar.
//! Also the window's name, which the taskbar and Alt+Tab show, and which side the window buttons are on.

use std::path::Path;
use std::sync::OnceLock;

use forge_core::theme::Theme;

/// What the title bar was last painted for, so it is only set again when the theme changes.
pub type Key = (u32, u32, u32);

pub fn key(theme: &Theme) -> Key {
    (theme.sidebar, theme.text, theme.border)
}

/// The name of the open folder; all of the path for one that has none (`F:\`).
pub fn project_name(root: &Path) -> String {
    root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| root.display().to_string())
}

/// What the system calls the window. The project comes first, because the taskbar cuts off the end.
pub fn window_title(root: &Path) -> String {
    format!("{} - Bracer", project_name(root))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowButton {
    Close,
    Minimize,
    Maximize,
}

/// The buttons that `layout` puts at the left of a title bar, in its order: `close,minimize,maximize:`. Everything
/// after the colon is at the right. None if Close is not at the left, where Bracer then has nothing.
fn at_the_left(layout: &str) -> Vec<WindowButton> {
    let left = layout.trim().trim_matches('\'').split(':').next().unwrap_or_default();
    let mut buttons = Vec::new();
    for name in left.split(',') {
        let button = match name.trim() {
            "close" => WindowButton::Close,
            "minimize" => WindowButton::Minimize,
            "maximize" => WindowButton::Maximize,
            _ => continue,
        };
        if !buttons.contains(&button) {
            buttons.push(button);
        }
    }
    if buttons.contains(&WindowButton::Close) { buttons } else { Vec::new() }
}

/// The window buttons this desktop has at the left of its windows. Empty where they are at the right, as on Windows.
/// The first call asks GNOME, which takes a few milliseconds; `main` makes it while the window is being prepared.
pub fn left_buttons() -> &'static [WindowButton] {
    static LEFT: OnceLock<Vec<WindowButton>> = OnceLock::new();
    LEFT.get_or_init(|| {
        if !cfg!(target_os = "linux") {
            return Vec::new();
        }
        let asked = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.wm.preferences", "button-layout"]).stdin(std::process::Stdio::null()).output();
        asked.ok().filter(|o| o.status.success()).map(|o| at_the_left(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
    })
}

/// The bar's colour, its text and its outline from `theme`. Dark themes also get the dark window buttons.
#[cfg(windows)]
pub fn apply(window: &gpui::Window, theme: &Theme) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const core::ffi::c_void, size: u32) -> i32;
    }
    const DARK_MODE: u32 = 20;
    const BORDER_COLOR: u32 = 34;
    const CAPTION_COLOR: u32 = 35;
    const TEXT_COLOR: u32 = 36;

    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::Win32(win) = handle.as_raw() else { return };
    let hwnd = win.hwnd.get();
    // COLORREF is 0x00BBGGRR.
    let colorref = |rgb: u32| ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
    let luminance = |rgb: u32| ((rgb >> 16) & 0xFF) * 299 + ((rgb >> 8) & 0xFF) * 587 + (rgb & 0xFF) * 114;
    let dark: u32 = (luminance(theme.sidebar) < 128_000) as u32;
    let set = |attribute: u32, value: u32| unsafe {
        DwmSetWindowAttribute(hwnd, attribute, &value as *const u32 as *const core::ffi::c_void, 4);
    };
    set(DARK_MODE, dark);
    set(CAPTION_COLOR, colorref(theme.sidebar));
    set(TEXT_COLOR, colorref(theme.text));
    set(BORDER_COLOR, colorref(theme.border));
}

#[cfg(not(windows))]
pub fn apply(_window: &gpui::Window, _theme: &Theme) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_named_after_the_project() {
        assert_eq!(window_title(Path::new("/home/me/my-app")), "my-app - Bracer");
        assert_eq!(window_title(Path::new("/")), "/ - Bracer");
    }

    #[test]
    fn the_buttons_are_where_the_desktop_has_them() {
        use WindowButton::*;
        assert_eq!(at_the_left("'close,minimize,maximize:'\n"), [Close, Minimize, Maximize]);
        assert_eq!(at_the_left("'close,maximize:menu'"), [Close, Maximize]);
        for right in ["'appmenu:minimize,maximize,close'", "':close'", "'menu,minimize:close'", "", "''"] {
            assert_eq!(at_the_left(right), [], "{right}");
        }
    }

    #[test]
    fn the_key_changes_with_the_theme() {
        assert_ne!(key(&Theme::dark()), key(&Theme::light()));
    }
}
