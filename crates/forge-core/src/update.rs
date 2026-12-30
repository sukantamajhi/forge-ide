//! Updating Bracer itself from its GitHub releases.
//!
//! Only runs when the user asks. The newest version is read from where the "latest release" link leads, not from
//! GitHub's API, which refuses a whole network after 60 anonymous requests in an hour. The setup must come from this
//! project's own release page and match the SHA-256 published beside it (`Bracer-Setup-<version>.exe.sha256`), both
//! when it is downloaded and again just before it is started.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::debug_install::{curl, sha256_hex};

const RELEASES: &str = "https://github.com/sukantamajhi/forge-ide/releases";

/// A release newer than the running program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// Without the `v`: `0.3.0`.
    pub version: String,
    /// The release's page: what is new, and every download.
    pub page: String,
    /// The Windows setup, if the release has one that can be verified.
    pub setup: Option<Setup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub url: String,
    pub sha256: String,
}

/// The address every page and file of a release is under. A debug build can be pointed at a test server; a release
/// build only ever asks GitHub.
fn releases() -> String {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var("FORGE_UPDATE_TEST_SERVER") {
        return base;
    }
    RELEASES.to_owned()
}

/// `v1.2.3` as numbers. Anything after a `-` or `+` is ignored.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let core = version.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let mut out = [0; 3];
    for slot in &mut out {
        *slot = match parts.next() {
            Some(part) => part.parse().ok()?,
            None => 0,
        };
    }
    parts.next().is_none().then_some(out)
}

/// The tag and version of the release at `page`, where the "latest release" link under `base` led, if it is newer
/// than `current`.
fn newer_release(page: &str, base: &str, current: &str) -> Result<Option<(String, String)>, String> {
    let tag = page.strip_prefix(base).and_then(|rest| rest.strip_prefix("/tag/")).ok_or("no published release was found")?;
    let latest = numbers(tag).filter(|_| tag.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))).ok_or_else(|| format!("the release has an unexpected version ({tag})"))?;
    let running = numbers(current).ok_or_else(|| format!("this build has an unexpected version ({current})"))?;
    Ok((latest > running).then(|| (tag.to_owned(), latest.map(|n| n.to_string()).join("."))))
}

/// The checksum in a `sha256sum` file: `<64 hex digits>  <file name>`.
fn read_checksum(text: &str) -> Option<String> {
    text.split_whitespace().next().filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())).map(str::to_ascii_lowercase)
}

/// curl's complaint in words that help.
fn explain(error: String) -> String {
    if error.ends_with("error: 403") || error.ends_with("error: 429") {
        "GitHub is refusing requests from this network for now, try again later".to_owned()
    } else if ["(6)", "(7)", "(28)"].iter().any(|code| error.contains(code)) {
        "GitHub could not be reached, check the internet connection".to_owned()
    } else {
        error
    }
}

/// Look up the latest release. `None` when `current` is the newest.
pub fn check(current: &str) -> Result<Option<Update>, String> {
    let base = releases();
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let page = curl(&["--max-time", "20", "--head", "--output", nowhere, "--write-out", "%{url_effective}", &format!("{base}/latest")]).map_err(explain)?;
    let page = String::from_utf8_lossy(&page).trim().to_owned();
    let Some((tag, version)) = newer_release(&page, &base, current)? else { return Ok(None) };
    let setup = if cfg!(windows) { find_setup(&format!("{base}/download/{tag}/Bracer-Setup-{version}.exe"))? } else { None };
    Ok(Some(Update { version, page, setup }))
}

/// The setup at `url` with its published checksum. `None` if the release has no checksum for it: it cannot be verified.
fn find_setup(url: &str) -> Result<Option<Setup>, String> {
    match curl(&["--max-time", "20", &format!("{url}.sha256")]) {
        Ok(text) => Ok(read_checksum(&String::from_utf8_lossy(&text)).map(|sha256| Setup { url: url.to_owned(), sha256 })),
        Err(error) if error.ends_with("error: 404") => Ok(None),
        Err(error) => Err(explain(error)),
    }
}

/// Download the setup into `dir` and verify it. Whatever an earlier update left there is removed.
pub fn download(update: &Update, dir: &Path) -> Result<PathBuf, String> {
    let setup = update.setup.as_ref().ok_or("the release has no setup for this computer")?;
    let bytes = curl(&[&setup.url]).map_err(explain)?;
    if sha256_hex(&bytes) != setup.sha256 {
        return Err("the download does not match its published checksum, so it was discarded".to_owned());
    }
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("Bracer-Setup-{}.exe", update.version));
    std::fs::write(&file, &bytes).map_err(|e| e.to_string())?;
    Ok(file)
}

/// Whether `exe` was put there by the setup, which leaves its uninstaller beside it. A copy that was built or
/// unpacked by hand is not replaced.
pub fn installed_by_setup(exe: &Path) -> bool {
    let Some(entries) = exe.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else { return false };
    cfg!(windows)
        && entries.flatten().any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("unins") && name.ends_with(".exe")
        })
}

/// Start the downloaded setup. It replaces the installed copy with the choices made when it was first installed
/// and opens Bracer again; the caller quits right after.
pub fn start(update: &Update, file: &Path) -> Result<(), String> {
    let expected = update.setup.as_ref().map(|s| s.sha256.as_str());
    let bytes = std::fs::read(file).map_err(|e| format!("could not read the setup: {e}"))?;
    if Some(sha256_hex(&bytes).as_str()) != expected {
        return Err("the setup changed after it was downloaded, so it was not started".to_owned());
    }
    // Not from the project folder: the setup would keep it in use.
    let dir = file.parent().unwrap_or(Path::new("."));
    Command::new(file).args(["/SILENT", "/NORESTART", "/relaunch=1"]).current_dir(dir).spawn().map(drop).map_err(|e| format!("could not start the setup: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_version_is_an_update() {
        let newer = |tag: &str, current: &str| newer_release(&format!("{RELEASES}/tag/{tag}"), RELEASES, current).unwrap().map(|(_, version)| version);
        assert_eq!(newer("v0.3.0", "0.2.0").as_deref(), Some("0.3.0"));
        assert_eq!(newer("v0.10.0", "0.9.9").as_deref(), Some("0.10.0"), "compared as numbers, not as text");
        assert_eq!(newer("v1.0", "0.9.9").as_deref(), Some("1.0.0"));
        assert_eq!(newer("v0.2.0", "0.2.0"), None);
        assert_eq!(newer("v0.1.9", "0.2.0"), None);
        for bad in ["nightly", "v1.2.3.4", "", "v9.9.9-/../../x", "v9.9.9-a@b"] {
            assert!(newer_release(&format!("{RELEASES}/tag/{bad}"), RELEASES, "0.2.0").is_err(), "{bad}");
        }
    }

    #[test]
    fn the_latest_link_must_lead_to_a_release_of_this_project() {
        // With nothing published, GitHub leads back to the list of releases.
        for page in [RELEASES, "https://evil.example/tag/v9.9.9", "https://github.com/someone/else/releases/tag/v9.9.9", "https://github.com/login"] {
            assert!(newer_release(page, RELEASES, "0.2.0").is_err(), "{page}");
        }
    }

    #[test]
    fn checksum_files_are_read() {
        let hash = "A501055480418c64437b9fcd52d101aa455cfdcce5294c14f67a36b8a0adb549";
        assert_eq!(read_checksum(&format!("{hash}  Bracer-Setup-0.3.0.exe\r\n")), Some(hash.to_ascii_lowercase()));
        for bad in ["", "Not Found", "abc123  file.exe"] {
            assert_eq!(read_checksum(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_setup_that_changed_on_disk_is_not_started() {
        let dir = std::env::temp_dir().join(format!("bracer-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Bracer-Setup-9.9.9.exe");
        std::fs::write(&file, b"not the setup").unwrap();
        let update = Update { version: "9.9.9".to_owned(), page: String::new(), setup: Some(Setup { url: String::new(), sha256: sha256_hex(b"the setup") }) };
        assert!(start(&update, &file).unwrap_err().contains("changed"));
        assert!(!installed_by_setup(&file));
        std::fs::write(dir.join("unins000.exe"), b"").unwrap();
        assert_eq!(installed_by_setup(&file), cfg!(windows));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn common_failures_are_explained() {
        assert!(explain("curl: (22) The requested URL returned error: 403".to_owned()).contains("try again later"));
        assert!(explain("curl: (6) Could not resolve host: github.com".to_owned()).contains("internet"));
        assert_eq!(explain("curl: (60) SSL certificate problem".to_owned()), "curl: (60) SSL certificate problem");
    }

    /// Asks GitHub for real, and downloads the setup if it can be verified. Run with `cargo test -p forge-core --lib real_update -- --ignored`.
    #[test]
    #[ignore]
    fn real_update_is_found_and_verified() {
        let update = check("0.0.1").unwrap().expect("a release");
        assert_eq!(check("999.0.0").unwrap(), None);
        // Releases up to 0.3.0 have no checksum file for the setup.
        if update.setup.is_some() {
            let dir = std::env::temp_dir().join(format!("bracer-update-real-{}", std::process::id()));
            let file = download(&update, &dir).unwrap();
            assert!(std::fs::read(&file).unwrap().starts_with(b"MZ"));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
