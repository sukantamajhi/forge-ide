//! Talks to the real open-vsx.org. Skipped when the network (or curl) is unavailable.

use forge_ext_host::{discover, openvsx, uninstall, vsix::install_vsix};

#[test]
fn a_real_theme_extension_downloads_verifies_and_installs() {
    let listing = match openvsx::lookup("dracula-theme.theme-dracula") {
        Ok(listing) => listing,
        Err(error) => {
            eprintln!("skipped: Open VSX is not reachable ({error})");
            return;
        }
    };
    assert_eq!(listing.id().to_lowercase(), "dracula-theme.theme-dracula");
    assert!(listing.sha256_url.is_some(), "the registry publishes a checksum");

    let dir = std::env::temp_dir().join(format!("forge-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let vsix = dir.join("theme.vsix");
    openvsx::download(&listing, &vsix).expect("download and checksum");

    let extensions = dir.join("extensions");
    let installed = install_vsix(&vsix, &extensions).expect("install");
    assert!(!installed.manifest.contributes.themes.is_empty(), "a theme extension contributes themes");
    let theme = &installed.manifest.contributes.themes[0];
    let path = installed.resolve(&theme.path).expect("a confined theme path");
    assert!(path.is_file(), "{} exists", path.display());
    eprintln!("installed {} with {} theme(s): {}", installed.id(), installed.manifest.contributes.themes.len(), installed.supported_summary());

    assert_eq!(discover(&extensions).unwrap().0.len(), 1);
    assert_eq!(uninstall(&extensions, &installed.id()).unwrap(), 1);
    assert_eq!(discover(&extensions).unwrap().0.len(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn icons_download_together_and_a_missing_or_foreign_one_is_reported() {
    let listings = match openvsx::search("python", 12) {
        Ok(listings) => listings,
        Err(error) => {
            eprintln!("skipped: Open VSX is not reachable ({error})");
            return;
        }
    };
    let dir = std::env::temp_dir().join(format!("forge-icons-{}-é", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let job = |url: &str, name: &str| openvsx::IconJob { url: url.to_owned(), file: dir.join(name) };
    let mut jobs: Vec<_> = listings.iter().filter_map(|l| Some(job(l.icon_url.as_deref()?, &l.icon_file_name()?))).collect();
    let good = jobs.len();
    assert!(good > 3);
    jobs.push(job("https://open-vsx.org/api/no-such/thing/1.0.0/file/icon.png", "none.png"));
    jobs.push(job("https://evil.example/icon.png", "evil.png"));
    let (start, mut told) = (std::time::Instant::now(), vec![None; jobs.len()]);
    openvsx::fetch_icons(&jobs, |i, ok| {
        assert_eq!(told[i].replace(ok), None, "told once");
        assert_eq!(jobs[i].file.is_file(), ok);
    });
    eprintln!("{good} icons in {:?}", start.elapsed());
    assert_eq!(told, (0..jobs.len()).map(|i| Some(i < good)).collect::<Vec<_>>());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), good, "nothing half-finished is left behind");
    std::fs::remove_dir_all(&dir).unwrap();
}
