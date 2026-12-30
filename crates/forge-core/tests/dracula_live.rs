//! The real Dracula extension from Open VSX, loaded by Bracer's own theme loader. Skipped when Open VSX is unreachable.

use forge_core::vscode_theme::load_theme_file;
use forge_ext_host::{openvsx, vsix::install_vsix};

#[test]
fn the_real_dracula_themes_load_with_dracula_colors() {
    let Ok(listing) = openvsx::lookup("dracula-theme.theme-dracula") else {
        eprintln!("skipped: Open VSX is not reachable");
        return;
    };
    let dir = std::env::temp_dir().join(format!("forge-dracula-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let vsix = dir.join("d.vsix");
    openvsx::download(&listing, &vsix).expect("download");
    let ext = install_vsix(&vsix, &dir.join("extensions")).expect("install");
    assert!(!ext.manifest.contributes.themes.is_empty());
    let mut loaded = Vec::new();
    for t in &ext.manifest.contributes.themes {
        let path = ext.resolve(&t.path).expect("confined path");
        let theme = load_theme_file(&path, &t.label, t.ui_theme.as_deref()).unwrap_or_else(|e| panic!("{}: {e}", t.label));
        eprintln!("{}: bg {:06x} text {:06x} accent {:06x} caret {:06x} error {:06x}", theme.name, theme.bg, theme.text, theme.accent, theme.caret, theme.error);
        loaded.push(theme);
    }
    // Dracula's editor background is #282A36 and its foreground #F8F8F2; the pro / soft variants share them.
    let main = loaded.iter().find(|t| t.name == "Dracula" || t.name.starts_with("Dracula")).expect("a Dracula theme");
    assert_eq!(main.bg, 0x282a36, "background");
    assert_eq!(main.text, 0xf8f8f2, "foreground");
    let _ = std::fs::remove_dir_all(&dir);
}
