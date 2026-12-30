//! Updating Bracer itself from its GitHub releases.
//!
//! Only runs when the user asks. The setup must come from this project's own release page and match the
//! SHA-256 published with it, both when it is downloaded and again just before it is started.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::debug_install::{curl, pick_asset, sha256_hex};

const RELEASE_API: &str = "https://api.github.com/repos/sukantamajhi/forge-ide/releases/latest";
const RELEASES: &str = "https://github.com/sukantamajhi/forge-ide/releases/";
const DOWNLOADS: &str = "https://github.com/sukantamajhi/forge-ide/releases/download/";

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

/// Where releases are listed, and what a download's address must start with. A debug build can be pointed at a
/// test server; a release build only ever asks GitHub.
fn source() -> (String, String) {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var("FORGE_UPDATE_TEST_SERVER") {
        return (format!("{base}/latest.json"), format!("{base}/"));
    }
    (RELEASE_API.to_owned(), DOWNLOADS.to_owned())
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

fn is_setup(name: &str) -> bool {
    name.contains("-Setup-") && name.ends_with(".exe")
}

/// What a GitHub release listing means for someone running `current`.
fn read_release(release: &Value, downloads: &str, current: &str) -> Result<Option<Update>, String> {
    let tag = release["tag_name"].as_str().ok_or("the release has no version")?;
    let latest = numbers(tag).ok_or_else(|| format!("the release has an unexpected version ({tag})"))?;
    let running = numbers(current).ok_or_else(|| format!("this build has an unexpected version ({current})"))?;
    if latest <= running {
        return Ok(None);
    }
    let page = release["html_url"].as_str().filter(|u| u.starts_with(RELEASES)).map_or_else(|| format!("{RELEASES}latest"), str::to_owned);
    let setup = pick_asset(release, downloads, is_setup).ok().map(|(_, url, sha256)| Setup { url, sha256 });
    Ok(Some(Update { version: latest.map(|n| n.to_string()).join("."), page, setup }))
}

/// curl's complaint in words that help. GitHub answers 403 or 429 once a network has made its 60 anonymous
/// requests for the hour, which other programs share.
fn explain(error: String) -> String {
    if error.ends_with("error: 403") || error.ends_with("error: 429") {
        "GitHub has had too many requests from this network, try again in an hour".to_owned()
    } else if ["(6)", "(7)", "(28)"].iter().any(|code| error.contains(code)) {
        "GitHub could not be reached, check the internet connection".to_owned()
    } else {
        error
    }
}

/// Ask GitHub for the latest release. `None` when `current` is the newest.
pub fn check(current: &str) -> Result<Option<Update>, String> {
    let (api, downloads) = source();
    let listing = curl(&["--max-time", "20", &api]).map_err(explain)?;
    let release: Value = serde_json::from_slice(&listing).map_err(|_| "unexpected reply from GitHub".to_owned())?;
    read_release(&release, &downloads, current)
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
    use serde_json::json;

    fn release(tag: &str) -> Value {
        json!({
            "tag_name": tag,
            "html_url": format!("{RELEASES}tag/{tag}"),
            "assets": [
                { "name": "bracer_0.3.0_amd64.deb", "browser_download_url": format!("{DOWNLOADS}{tag}/bracer_0.3.0_amd64.deb"), "digest": "sha256:11" },
                { "name": "Bracer-Setup-0.3.0.exe", "browser_download_url": format!("{DOWNLOADS}{tag}/Bracer-Setup-0.3.0.exe"), "digest": "sha256:AB" },
            ],
        })
    }

    #[test]
    fn only_a_newer_version_is_an_update() {
        let newer = |tag: &str, current: &str| read_release(&release(tag), DOWNLOADS, current).unwrap().is_some();
        assert!(newer("v0.3.0", "0.2.0"));
        assert!(newer("v0.10.0", "0.9.9"), "compared as numbers, not as text");
        assert!(newer("v1.0", "0.9.9"));
        assert!(!newer("v0.2.0", "0.2.0"));
        assert!(!newer("v0.1.9", "0.2.0"));
        for bad in ["nightly", "v1.2.3.4", ""] {
            assert!(read_release(&release(bad), DOWNLOADS, "0.2.0").is_err(), "{bad}");
        }
    }

    #[test]
    fn the_setup_is_taken_from_this_projects_downloads_only() {
        let update = read_release(&release("v0.3.0"), DOWNLOADS, "0.2.0").unwrap().unwrap();
        assert_eq!(update.version, "0.3.0");
        assert_eq!(update.page, format!("{RELEASES}tag/v0.3.0"));
        assert_eq!(update.setup, Some(Setup { url: format!("{DOWNLOADS}v0.3.0/Bracer-Setup-0.3.0.exe"), sha256: "ab".to_owned() }));

        // Still an update, but one to fetch by hand from the release page.
        let mut elsewhere = release("v0.3.0");
        elsewhere["assets"][1]["browser_download_url"] = json!("https://evil.example/Bracer-Setup-0.3.0.exe");
        elsewhere["html_url"] = json!("https://evil.example/");
        let update = read_release(&elsewhere, DOWNLOADS, "0.2.0").unwrap().unwrap();
        assert_eq!((update.setup, update.page), (None, format!("{RELEASES}latest")));
        let mut unverifiable = release("v0.3.0");
        unverifiable["assets"][1]["digest"] = Value::Null;
        assert_eq!(read_release(&unverifiable, DOWNLOADS, "0.2.0").unwrap().unwrap().setup, None);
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
        assert!(explain("curl: (22) The requested URL returned error: 403".to_owned()).contains("too many requests"));
        assert!(explain("curl: (6) Could not resolve host: api.github.com".to_owned()).contains("internet"));
        assert_eq!(explain("curl: (60) SSL certificate problem".to_owned()), "curl: (60) SSL certificate problem");
    }

    /// Asks GitHub and downloads for real. Run with `cargo test -p forge-core --lib real_update -- --ignored`.
    #[test]
    #[ignore]
    fn real_update_is_found_and_verified() {
        let update = check("0.0.1").unwrap().expect("a release");
        let dir = std::env::temp_dir().join(format!("bracer-update-real-{}", std::process::id()));
        let file = download(&update, &dir).unwrap();
        assert!(std::fs::read(&file).unwrap().starts_with(b"MZ"));
        assert_eq!(check("999.0.0").unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
