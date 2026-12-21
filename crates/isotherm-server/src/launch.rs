//! Desktop start: opens the UI in its own browser window (app window for the
//! measuring app, kiosk full screen for the game) and reports when the user
//! closed it, so the server can stop with it.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::ui::Ui;

const CHROMIUMS: &[&str] = &[
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "brave-browser",
    "microsoft-edge",
    "vivaldi",
];

fn which(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .or_else(|| windows_browser(name))
}

/// Edge and Chrome on Windows are not on PATH, but at fixed places.
fn windows_browser(name: &str) -> Option<std::path::PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let rel = match name {
        "microsoft-edge" => r"Microsoft\Edge\Application\msedge.exe",
        "google-chrome" => r"Google\Chrome\Application\chrome.exe",
        _ => return None,
    };
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|d| Path::new(&d).join(rel))
        .find(|p| p.is_file())
}

/// A browser window we started and can wait for, or `None` if the system
/// browser was asked to open the page (then we cannot tell when it closes).
pub fn open(url: &str, ui: Ui, profile: &Path) -> std::io::Result<Option<Child>> {
    let _ = std::fs::create_dir_all(profile);
    if let Some(bin) = CHROMIUMS.iter().find_map(|b| which(b)) {
        let mut cmd = Command::new(bin);
        cmd.arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-features=Translate",
            ])
            .arg("--autoplay-policy=no-user-gesture-required");
        match ui {
            Ui::App => cmd
                .arg(format!("--app={url}"))
                .arg("--window-size=1400,900"),
            Ui::Game => cmd
                .args([
                    "--kiosk",
                    "--noerrdialogs",
                    "--disable-infobars",
                    "--disable-pinch",
                    "--overscroll-history-navigation=0",
                ])
                .arg(url),
        };
        tracing::info!("opening {url} in {}", cmd.get_program().to_string_lossy());
        return cmd
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(Some);
    }
    if let Some(ff) = which("firefox") {
        let mut cmd = Command::new(ff);
        cmd.arg("--new-instance").arg("--profile").arg(profile);
        if ui == Ui::Game {
            cmd.arg("--kiosk");
        }
        cmd.arg(url);
        tracing::info!("opening {url} in Firefox");
        return cmd
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(Some);
    }
    tracing::info!("opening {url} in the default browser");
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    cmd.arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    Ok(None)
}

/// Default data directory for desktop use: `$XDG_DATA_HOME/isotherm` or
/// `~/.local/share/isotherm`; on Windows `%LOCALAPPDATA%\Isotherm`.
pub fn default_data_dir() -> std::path::PathBuf {
    if cfg!(windows) {
        if let Some(d) = std::env::var_os("LOCALAPPDATA") {
            return Path::new(&d).join("Isotherm");
        }
    }
    if let Some(d) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        return Path::new(&d).join("isotherm");
    }
    match std::env::var_os("HOME") {
        Some(h) => Path::new(&h).join(".local/share/isotherm"),
        None => "data".into(),
    }
}

/// Opens a web page outside the app, in the user's browser.
pub fn open_external(url: &str) {
    let mut cmd = if cfg!(windows) {
        // Not through cmd: '&' in the address would end it.
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
    };
    if let Err(e) = cmd.arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        tracing::warn!("cannot open {url}: {e}");
    }
}

/// Where downloads (CSV, photos, raw data) go: ~/Downloads/Isotherm.
pub fn download_dir() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let downloads = std::env::var_os("XDG_DOWNLOAD_DIR")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."));
    downloads.join("Isotherm")
}

