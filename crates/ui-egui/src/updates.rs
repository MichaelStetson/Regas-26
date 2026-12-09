//! Updates. Regas asks GitHub for its latest public release as it starts
//! (Options › Preferences › General: "Check for updates when Regas starts")
//! and when Help › Check for Software Updates… is chosen. A newer one opens
//! a window: Update, Cancel, Don't Show Again. Clicking Update downloads
//! this platform's release binary (`Regas.exe`, `Regas-linux-x86_64`,
//! `Regas-linux-arm64`, `Regas-macos-arm64`, or `Regas-macos-x86_64`),
//! verifies its SHA-256 against GitHub's digest, swaps it in place as Regas
//! closes, and relaunches automatically. Requests go through the system's
//! `curl`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Deserialize;

use crate::app::BananaApp;
use crate::egui::{self, RichText, vec2};
use crate::i18n::tr;

/// The public repository's latest release (drafts and pre-releases left
/// out by GitHub).
const LATEST: &str = "https://api.github.com/repos/MichaelStetson/Regas-26/releases/latest";
/// What a release's pages and files must start with.
const RELEASES: &str = "https://github.com/MichaelStetson/Regas-26/releases/";

/// A release's version: its numbers and its pre-release part ("alpha.1").
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    numbers: [u64; 3],
    pre: Option<String>,
}

impl Version {
    /// "0.3.0", "v0.3.0", "0.1.0-ultra-alpha.2".
    pub(crate) fn parse(s: &str) -> Option<Version> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p.to_string())),
            None => (s, None),
        };
        let mut numbers = [0u64; 3];
        let parts: Vec<&str> = core.split('.').collect();
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        for (n, p) in numbers.iter_mut().zip(&parts) {
            *n = p.parse().ok()?;
        }
        Some(Version { numbers, pre })
    }

    /// This program's.
    pub(crate) fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
            numbers: [0, 0, 0],
            pre: None,
        })
    }

    /// Whether it comes after `other` (a release after its pre-releases;
    /// pre-releases of the same numbers by their text).
    pub(crate) fn newer_than(&self, other: &Version) -> bool {
        match self.numbers.cmp(&other.numbers) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => match (&self.pre, &other.pre) {
                (None, Some(_)) => true,
                (Some(a), Some(b)) => a > b,
                _ => false,
            },
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [a, b, c] = self.numbers;
        if a >= 26 {
            write!(f, "{a}.{b:02}.{c}")?;
        } else {
            write!(f, "{a}.{b}.{c}")?;
        }
        if let Some(p) = &self.pre {
            write!(f, "-{p}")?;
        }
        Ok(())
    }
}

/// Opens an `http://` or `https://` URL in the system's default browser.
/// Works inside both the main window and floating OS viewports without
/// requiring `eframe`'s optional `webbrowser` feature.
pub(crate) fn open_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let _ = std::process::Command::new(
            PathBuf::from(root).join("System32").join("rundll32.exe"),
        )
        .args(["url.dll,FileProtocolHandler", url])
        .creation_flags(NO_WINDOW)
        .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(url)
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// A release Regas can update to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Release {
    pub version: Version,
    /// Release title on GitHub, if set.
    pub name: String,
    /// Markdown release notes / changelog from GitHub.
    pub body: String,
    /// Its page on GitHub.
    pub page: String,
    /// This system's installer or standalone binary, when there is one to run.
    pub setup: Option<Asset>,
}

/// A file of a release.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Its SHA-256, as GitHub gives it.
    pub sha256: Option<[u8; 32]>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    size: u64,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

/// The asset suffix / filename for this OS and CPU architecture.
fn setup_suffix() -> Option<&'static str> {
    if cfg!(windows) {
        Some(if cfg!(target_arch = "aarch64") {
            "-windows-arm64-setup.exe"
        } else {
            "-windows-x64-setup.exe"
        })
    } else if cfg!(target_os = "macos") {
        Some(if cfg!(target_arch = "aarch64") {
            "Regas-macos-arm64"
        } else {
            "Regas-macos-x86_64"
        })
    } else if cfg!(target_os = "linux") {
        Some(if cfg!(target_arch = "aarch64") {
            "Regas-linux-arm64"
        } else {
            "Regas-linux-x86_64"
        })
    } else {
        None
    }
}

/// Standalone binary asset name for this OS/arch when no `-setup.exe` exists.
fn portable_name(suffix: &str) -> Option<&'static str> {
    if suffix.ends_with("-windows-x64-setup.exe") {
        Some("Regas.exe")
    } else if suffix.ends_with("-windows-arm64-setup.exe") {
        Some("Regas-windows-arm64.exe")
    } else {
        None
    }
}

/// A digest's text ("sha256:…") as bytes.
fn parse_sha256(digest: &str) -> Option<[u8; 32]> {
    let hex = digest.strip_prefix("sha256:")?;
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// The release GitHub's answer `json` describes, with this system's
/// installer (`suffix`) or portable `Regas.exe` when it has one; none for
/// drafts, pre-releases and pages or files outside Regas's releases.
fn parse_release(json: &str, suffix: Option<&str>) -> Result<Release, String> {
    let r: ApiRelease =
        serde_json::from_str(json).map_err(|e| format!("an answer not understood ({e})"))?;
    if r.draft || r.prerelease {
        return Err("no release".into());
    }
    let version = Version::parse(&r.tag_name)
        .ok_or_else(|| format!("a version not understood ({})", r.tag_name))?;
    if !r.html_url.starts_with(RELEASES) {
        return Err("a page outside Regas's releases".into());
    }
    let setup = suffix.and_then(|suffix| {
        let valid = |a: &&ApiAsset| a.browser_download_url.starts_with(RELEASES);
        r.assets
            .iter()
            .find(|a| valid(a) && (a.name.eq_ignore_ascii_case(suffix) || a.name.ends_with(suffix)))
            .or_else(|| {
                let fallback = portable_name(suffix)?;
                r.assets
                    .iter()
                    .find(|a| valid(a) && a.name.eq_ignore_ascii_case(fallback))
            })
            .map(|a| Asset {
                name: a.name.clone(),
                url: a.browser_download_url.clone(),
                size: a.size,
                sha256: a.digest.as_deref().and_then(parse_sha256),
            })
    });
    Ok(Release {
        version,
        name: r.name,
        body: r.body,
        page: r.html_url,
        setup,
    })
}

/// The system's `curl`, its console window hidden on Windows.
fn curl() -> std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mut c =
            std::process::Command::new(PathBuf::from(root).join("System32").join("curl.exe"));
        const NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(NO_WINDOW);
        c
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/curl")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::process::Command::new("curl")
    }
}

/// Asks GitHub for the latest release.
fn fetch_latest() -> Result<Release, String> {
    let agent = format!("Regas/{}", env!("CARGO_PKG_VERSION"));
    let out = curl()
        .args(["-fsSL", "--max-time", "20", "-A", &agent])
        .args(["-H", "Accept: application/vnd.github+json", LATEST])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("curl could not run ({e})"))?;
    if !out.status.success() {
        return Err(format!(
            "no answer from GitHub (curl {})",
            out.status.code().unwrap_or(-1)
        ));
    }
    parse_release(&String::from_utf8_lossy(&out.stdout), setup_suffix())
}

/// Whether Regas was installed by its installer (its uninstaller lies
/// beside it).
fn installed() -> bool {
    cfg!(windows)
        && std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("unins000.exe")))
            .is_some_and(|u| u.is_file())
}

/// Whether `asset` is a setup installer (else a standalone portable `Regas.exe`).
fn is_setup_installer(asset: &Asset) -> bool {
    asset.name.to_ascii_lowercase().ends_with("-setup.exe")
}

/// Whether `release` can be downloaded and applied automatically on this machine.
fn can_auto_update(release: &Release) -> bool {
    match &release.setup {
        Some(a) if is_setup_installer(a) => installed(),
        Some(_) => cfg!(any(windows, target_os = "linux", target_os = "macos")),
        None => false,
    }
}

/// Staging path in temp dir for the downloaded update of `release`.
fn staged_path(release: &Release, asset: &Asset) -> PathBuf {
    if is_setup_installer(asset) {
        std::env::temp_dir().join(&asset.name)
    } else if cfg!(windows) {
        std::env::temp_dir().join(format!("Regas-update-{}.exe", release.version))
    } else {
        std::env::temp_dir().join(format!("regas-update-{}", release.version))
    }
}

/// SHA-256 (FIPS 180-4).
#[allow(clippy::needless_range_loop)]
pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let (whole, rest) = data.as_chunks::<64>();
    let mut tail = rest.to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_be_bytes());
    let blocks = whole.iter().chain(tail.as_chunks::<64>().0);
    for block in blocks {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(v);
        }
    }
    let mut out = [0u8; 32];
    for (o, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *o = v.to_be_bytes();
    }
    out
}

/// Whether the file at `path` is `asset` (its size, and its SHA-256 when
/// GitHub gives one).
fn matches(path: &Path, asset: &Asset) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    bytes.len() as u64 == asset.size && asset.sha256.is_none_or(|s| sha256(&bytes) == s)
}

/// Downloads `asset` to `dest`, the bytes so far in `done`, stopping when
/// `cancel` is set; checked once in.
fn download(
    asset: &Asset,
    dest: &Path,
    done: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if matches(dest, asset) {
        done.store(asset.size, Ordering::Relaxed);
        return Ok(());
    }
    let part = dest.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let mut child = curl()
        .args(["-fsSL", "--max-time", "3600", "-o"])
        .arg(&part)
        .arg(&asset.url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("curl could not run ({e})"))?;
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&part);
            return Err("cancelled".into());
        }
        if let Ok(m) = std::fs::metadata(&part) {
            done.store(m.len(), Ordering::Relaxed);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    };
    if !status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "the download failed (curl {})",
            status.code().unwrap_or(-1)
        ));
    }
    if !matches(&part, asset) {
        let _ = std::fs::remove_file(&part);
        return Err("the file downloaded is damaged (its checksum differs from GitHub's)".into());
    }
    std::fs::rename(&part, dest).map_err(|e| e.to_string())
}

/// What a background job leaves for the window.
type Slot<T> = Arc<Mutex<Option<T>>>;

/// Where the window is.
#[derive(Debug)]
enum State {
    /// Asking GitHub.
    Checking(Slot<Result<Release, String>>),
    Available(Release),
    UpToDate,
    Failed(String),
    Downloading {
        release: Release,
        done: Arc<AtomicU64>,
        cancel: Arc<AtomicBool>,
        result: Slot<Result<PathBuf, String>>,
    },
    /// Downloaded: its installer runs as BananaV closes.
    Ready(Release),
}

/// What a button of the window asks for.
enum Act {
    Update(Release),
    DontShowAgain,
    Exit,
}

/// The updates' window (none shows while Regas checks as it starts, nor
/// when it finds nothing then).
#[derive(Debug)]
pub struct UpdateDialog {
    /// Asked for from the Help menu: says what it found, whatever it is.
    manual: bool,
    /// Whether the inline changelog panel is currently expanded.
    show_changelog: bool,
    state: State,
}

impl UpdateDialog {
    fn start(manual: bool) -> UpdateDialog {
        let slot: Slot<Result<Release, String>> = Arc::default();
        let into = slot.clone();
        let _ = std::thread::Builder::new()
            .name("bv-updates".into())
            .spawn(move || {
                let found = fetch_latest();
                if let Ok(mut s) = into.lock() {
                    *s = Some(found);
                }
            });
        UpdateDialog {
            manual,
            show_changelog: false,
            state: State::Checking(slot),
        }
    }

    /// The window as it shows `version` found (screen tests).
    pub(crate) fn found(version: &str) -> UpdateDialog {
        UpdateDialog {
            manual: true,
            show_changelog: false,
            state: State::Available(Release {
                version: Version::parse(version).unwrap_or_else(Version::current),
                name: format!("Regas {version}"),
                body: String::new(),
                page: format!("{RELEASES}tag/v{version}"),
                setup: None,
            }),
        }
    }

    /// Takes what the background jobs left.
    fn poll(&mut self) {
        let next = match &self.state {
            State::Checking(slot) => match slot.lock().ok().and_then(|mut s| s.take()) {
                Some(Ok(r)) if r.version.newer_than(&Version::current()) => {
                    Some(State::Available(r))
                }
                Some(Ok(_)) => Some(State::UpToDate),
                Some(Err(e)) => Some(State::Failed(e)),
                None => None,
            },
            State::Downloading {
                release, result, ..
            } => match result.lock().ok().and_then(|mut s| s.take()) {
                Some(Ok(_)) => Some(State::Ready(release.clone())),
                Some(Err(e)) => Some(State::Failed(e)),
                None => None,
            },
            _ => None,
        };
        if let Some(n) = next {
            self.state = n;
        }
    }

    /// Update: downloads the update binary/installer (on Windows), or opens
    /// the release's page elsewhere.
    fn update(&mut self, ctx: &egui::Context, release: Release) {
        if can_auto_update(&release)
            && let Some(asset) = release.setup.clone()
        {
            let done = Arc::new(AtomicU64::new(0));
            let cancel = Arc::new(AtomicBool::new(false));
            let result: Slot<Result<PathBuf, String>> = Arc::default();
            let dest = staged_path(&release, &asset);
            let (d, c, r) = (done.clone(), cancel.clone(), result.clone());
            let repaint = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("bv-update-download".into())
                .spawn(move || {
                    let got = download(&asset, &dest, &d, &c).map(|()| dest);
                    if let Ok(mut s) = r.lock() {
                        *s = Some(got);
                    }
                    repaint.request_repaint();
                });
            self.state = State::Downloading {
                release,
                done,
                cancel,
                result,
            };
        } else {
            open_url(&release.page);
            self.state = State::Ready(release);
        }
    }

    /// Draws the window; `false` once it is closed.
    pub fn show(&mut self, ctx: &egui::Context, app: &mut BananaApp) -> bool {
        let was_downloading = matches!(self.state, State::Downloading { .. });
        self.poll();
        let busy = matches!(self.state, State::Checking(_) | State::Downloading { .. });
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        // As Regas starts, only a newer release shows a window.
        if !self.manual {
            match &self.state {
                State::Checking(_) => return true,
                State::UpToDate | State::Failed(_) => return false,
                _ => {}
            }
        }
        // Download finished & verified: immediately stage and trigger exit so
        // the new binary swaps in place and relaunches with zero extra clicks.
        if was_downloading
            && let State::Ready(r) = &self.state
            && can_auto_update(r)
            && let Some(asset) = &r.setup
        {
            app.install_on_exit = Some(staged_path(r, asset));
            app.request(crate::app::Pending::Exit);
            return false;
        }
        let (mut open, mut close) = (true, false);
        let mut action: Option<Act> = None;
        let ready_here = matches!(&self.state, State::Ready(r) if can_auto_update(r));
        crate::floating::Window::new(tr("Regas Update"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(380.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                let button = |ui: &mut egui::Ui, text: &str| {
                    ui.add(egui::Button::new(text).min_size(vec2(80.0, 0.0)))
                };
                match &self.state {
                    State::Checking(_) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(tr("Looking for a newer Regas…"));
                        });
                        close = button(ui, tr("Cancel")).clicked();
                    }
                    State::Available(r) => {
                        ui.label(
                            RichText::new(trf!(
                                "Regas {} is available (you have {}).",
                                r.version,
                                Version::current()
                            ))
                            .strong(),
                        );
                        let toggle_label = if self.show_changelog {
                            format!("▾ {}", tr("What's new in this version"))
                        } else {
                            format!("▸ {}", tr("What's new in this version"))
                        };
                        if ui.link(toggle_label).clicked() {
                            self.show_changelog = !self.show_changelog;
                        }
                        if self.show_changelog {
                            egui::Frame::group(ui.style())
                                .fill(crate::theme::panel_dark())
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_min_width(420.0);
                                    ui.set_max_width(480.0);
                                    egui::ScrollArea::vertical()
                                        .max_height(240.0)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            paint_changelog(ui, &r.name, &r.body);
                                        });
                                    ui.add_space(4.0);
                                    if ui.link(tr("Open release page on GitHub ↗")).clicked() {
                                        open_url(&r.page);
                                    }
                                });
                        }
                        let installs = can_auto_update(r);
                        ui.horizontal(|ui| {
                            let tip = if installs {
                                tr("Downloads and verifies the update, then applies it as Regas closes.")
                            } else {
                                tr("Opens its download page.")
                            };
                            if button(ui, tr("Update")).on_hover_text(tip).clicked() {
                                action = Some(Act::Update(r.clone()));
                            }
                            close |= button(ui, tr("Cancel")).clicked();
                            if button(ui, tr("Don't Show Again"))
                                .on_hover_text(tr(
                                    "Regas stops looking for updates as it starts (Options › Preferences › General turns it back on; Help › Check for Software Updates… looks at any time).",
                                ))
                                .clicked()
                            {
                                action = Some(Act::DontShowAgain);
                                close = true;
                            }
                        });
                    }
                    State::UpToDate => {
                        ui.label(trf!(
                            "You have the latest Regas ({}).",
                            Version::current()
                        ));
                        close = button(ui, "OK").clicked();
                    }
                    State::Failed(e) => {
                        ui.label(trf!("Regas could not look for updates: {}.", e));
                        close = button(ui, "OK").clicked();
                    }
                    State::Downloading {
                        release,
                        done,
                        cancel,
                        ..
                    } => {
                        let size = release.setup.as_ref().map_or(0, |a| a.size).max(1);
                        let got = done.load(Ordering::Relaxed).min(size);
                        ui.label(trf!("Downloading Regas {}…", release.version));
                        ui.add(
                            egui::ProgressBar::new(got as f32 / size as f32)
                                .desired_width(360.0)
                                .text(format!(
                                    "{} / {}",
                                    crate::fmt::bytes(got as f64),
                                    crate::fmt::bytes(size as f64)
                                )),
                        );
                        if button(ui, tr("Cancel")).clicked() {
                            cancel.store(true, Ordering::Relaxed);
                            close = true;
                        }
                    }
                    State::Ready(r) => {
                        if ready_here {
                            ui.label(trf!(
                                "Regas {} is downloaded and verified. Click Install Now to restart and update.",
                                r.version
                            ));
                            ui.horizontal(|ui| {
                                if button(ui, tr("Install Now")).clicked() {
                                    action = Some(Act::Exit);
                                    close = true;
                                }
                                close |= button(ui, tr("Later")).clicked();
                            });
                        } else {
                            ui.label(tr(
                                "The download page opened in your browser: install the new version from there.",
                            ));
                            close = button(ui, "OK").clicked();
                        }
                    }
                }
            });
        match action {
            Some(Act::Update(r)) => self.update(ctx, r),
            Some(Act::DontShowAgain) => {
                app.settings.prefs.check_updates = false;
                let _ = app.settings.save();
            }
            Some(Act::Exit) => app.request(crate::app::Pending::Exit),
            None => {}
        }
        // Downloaded: applied as Regas closes, whatever is pressed.
        if let State::Ready(r) = &self.state
            && ready_here
            && let Some(asset) = &r.setup
        {
            app.install_on_exit = Some(staged_path(r, asset));
        }
        if !open && let State::Downloading { cancel, .. } = &self.state {
            cancel.store(true, Ordering::Relaxed);
        }
        open && !close
    }
}

/// Renders GitHub Markdown release notes cleanly inside the Update dialog
/// (headings, bullet lists, inline `**bold**` and `` `code` `` spans).
fn paint_changelog(ui: &mut egui::Ui, title: &str, body: &str) {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        if !title.trim().is_empty() {
            ui.label(RichText::new(title.trim()).strong());
        }
        ui.label(
            RichText::new(tr("No release notes were included with this version."))
                .color(crate::theme::text_dim()),
        );
        return;
    }
    ui.spacing_mut().item_spacing.y = 4.0;
    for raw_line in trimmed.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            ui.add_space(4.0);
            continue;
        }
        if let Some(h) = line.strip_prefix("### ") {
            ui.add_space(4.0);
            ui.label(RichText::new(strip_md(h)).strong().size(13.0));
        } else if let Some(h) = line.strip_prefix("## ") {
            ui.add_space(2.0);
            ui.label(
                RichText::new(strip_md(h))
                    .strong()
                    .size(14.5)
                    .color(crate::theme::banana()),
            );
        } else if let Some(h) = line.strip_prefix("# ") {
            ui.label(
                RichText::new(strip_md(h))
                    .strong()
                    .size(15.5)
                    .color(crate::theme::banana()),
            );
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            ui.horizontal_top(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new("•").color(crate::theme::banana()));
                ui.label(inline_md_job(item, ui));
            });
        } else {
            ui.label(inline_md_job(line, ui));
        }
    }
}

/// Strips inline Markdown markers (`**`, `` ` ``) for plain headings.
fn strip_md(s: &str) -> String {
    s.replace("**", "").replace('`', "")
}

/// Builds a `LayoutJob` for a paragraph/bullet line with `**bold**` and
/// `` `code` `` spans styled cleanly.
fn inline_md_job(text: &str, ui: &egui::Ui) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width().max(260.0);
    let base = TextFormat {
        font_id: egui::FontId::proportional(12.5),
        color: crate::theme::text(),
        ..Default::default()
    };
    let bold_fmt = TextFormat {
        font_id: egui::FontId::proportional(12.5),
        color: egui::Color32::WHITE,
        ..Default::default()
    };
    let code_fmt = TextFormat {
        font_id: egui::FontId::monospace(11.5),
        color: crate::theme::banana(),
        background: crate::theme::panel(),
        ..Default::default()
    };
    let mut rest = text;
    while !rest.is_empty() {
        let next_bold = rest.find("**");
        let next_code = rest.find('`');
        let next = match (next_bold, next_code) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let Some(pos) = next else {
            job.append(rest, 0.0, base.clone());
            break;
        };
        if pos > 0 {
            job.append(&rest[..pos], 0.0, base.clone());
        }
        rest = &rest[pos..];
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
        {
            job.append(&after[..end], 0.0, bold_fmt.clone());
            rest = &after[end + 2..];
        } else if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            job.append(&after[..end], 0.0, code_fmt.clone());
            rest = &after[end + 1..];
        } else {
            let ch_len = rest.chars().next().map_or(1, char::len_utf8);
            job.append(&rest[..ch_len], 0.0, base.clone());
            rest = &rest[ch_len..];
        }
    }
    job
}

/// Applies the downloaded update as Regas closes: runs a `-setup.exe`
/// installer directly, or swaps a standalone portable `Regas.exe` in place
/// once this process exits and relaunches it.
pub(crate) fn run_installer(setup: &Path) {
    let is_setup = setup
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with("-setup.exe"));
    if is_setup {
        let _ = std::process::Command::new(setup).spawn();
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let Ok(current) = std::env::current_exe() else {
            return;
        };
        let pid = std::process::id();
        let script_path = std::env::temp_dir().join(format!("regas-apply-update-{pid}.cmd"));
        let src = setup.to_string_lossy().replace('"', "");
        let dst = current.to_string_lossy().replace('"', "");
        let script = format!(
            "@echo off\r\n\
             set \"SRC={src}\"\r\n\
             set \"DST={dst}\"\r\n\
             set \"PID={pid}\"\r\n\
             set /a TRIES=0\r\n\
             :wait\r\n\
             set /a TRIES+=1\r\n\
             if %TRIES% GTR 40 goto copy\r\n\
             tasklist /FI \"PID eq %PID%\" 2>NUL | find /I \"%PID%\" >NUL\r\n\
             if not errorlevel 1 (\r\n\
                 timeout /t 1 /nobreak >NUL\r\n\
                 goto wait\r\n\
             )\r\n\
             :copy\r\n\
             set /a CTRIES=0\r\n\
             :copyloop\r\n\
             set /a CTRIES+=1\r\n\
             if %CTRIES% GTR 30 goto done\r\n\
             move /Y \"%SRC%\" \"%DST%\" >NUL 2>&1\r\n\
             if errorlevel 1 (\r\n\
                 copy /Y \"%SRC%\" \"%DST%\" >NUL 2>&1\r\n\
                 if errorlevel 1 (\r\n\
                     timeout /t 1 /nobreak >NUL\r\n\
                     goto copyloop\r\n\
                 )\r\n\
                 del /F /Q \"%SRC%\" >NUL 2>&1\r\n\
             )\r\n\
             start \"\" \"%DST%\"\r\n\
             :done\r\n\
             del /F /Q \"%~f0\" >NUL 2>&1\r\n"
        );
        if std::fs::write(&script_path, script).is_ok() {
            const NO_WINDOW: u32 = 0x0800_0000;
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            let _ = std::process::Command::new(PathBuf::from(root).join("System32").join("cmd.exe"))
                .args(["/C"])
                .arg(&script_path)
                .creation_flags(NO_WINDOW)
                .spawn();
        }
    }
    #[cfg(unix)]
    {
        let Ok(current) = std::env::current_exe() else {
            return;
        };
        // Follow AppImage path on Linux if running as an AppImage.
        let target = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .unwrap_or(current);
        let pid = std::process::id();
        let script_path = std::env::temp_dir().join(format!("regas-apply-update-{pid}.sh"));
        let esc = |p: &Path| p.to_string_lossy().replace('\'', "'\\''");
        let src = esc(setup);
        let dst = esc(&target);
        // On macOS inside a `.app/Contents/MacOS/` bundle, re-sign ad-hoc and
        // relaunch via `open -n` so Dock & window focus work cleanly.
        let relaunch = if cfg!(target_os = "macos") {
            r#"case "$DST" in
  *.app/Contents/MacOS/*)
    APP="${DST%/Contents/MacOS/*}"
    codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
    open -n "$APP" >/dev/null 2>&1 &
    ;;
  *)
    "$DST" >/dev/null 2>&1 &
    ;;
esac"#
        } else {
            r#""$DST" >/dev/null 2>&1 &"#
        };
        let script = format!(
            "#!/bin/sh\n\
             SRC='{src}'\n\
             DST='{dst}'\n\
             PID={pid}\n\
             i=0\n\
             while kill -0 \"$PID\" 2>/dev/null && [ \"$i\" -lt 40 ]; do\n\
               sleep 0.25\n\
               i=$((i + 1))\n\
             done\n\
             chmod +x \"$SRC\" 2>/dev/null || true\n\
             if mv -f \"$SRC\" \"$DST\" 2>/dev/null || (cp -f \"$SRC\" \"$DST\" && rm -f \"$SRC\"); then\n\
               chmod +x \"$DST\" 2>/dev/null || true\n\
               {relaunch}\n\
             fi\n\
             rm -f \"$0\" 2>/dev/null || true\n"
        );
        if std::fs::write(&script_path, script).is_ok() {
            let _ = std::process::Command::new("/bin/sh")
                .arg(&script_path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = std::process::Command::new(setup).spawn();
    }
}

impl BananaApp {
    /// Help › Check for Software Updates… (`manual`), and the check as
    /// BananaV starts.
    pub(crate) fn check_updates(&mut self, manual: bool) {
        if !manual && self.menu_dialogs.more.updates.is_some() {
            return;
        }
        self.menu_dialogs.more.updates = Some(UpdateDialog::start(manual));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha256_gives_the_standards_digests() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // A million a's: many blocks.
        assert_eq!(
            hex(&sha256(&vec![b'a'; 1_000_000])),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn versions_compare_as_releases_do() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("v0.3.0").newer_than(&v("0.2.0")));
        assert!(v("0.2.1").newer_than(&v("0.2.0")));
        assert!(v("1.0").newer_than(&v("0.9.9")));
        assert!(!v("0.2.0").newer_than(&v("0.2.0")));
        assert!(!v("0.1.0").newer_than(&v("0.2.0")));
        // A release after its pre-releases.
        assert!(v("0.1.0").newer_than(&v("0.1.0-ultra-alpha.2")));
        assert!(!v("0.1.0-ultra-alpha.2").newer_than(&v("0.1.0")));
        assert_eq!(v("v0.1.0-ultra-alpha.2").to_string(), "0.1.0-ultra-alpha.2");
        assert!(Version::parse("not a version").is_none());
    }

    #[test]
    fn githubs_answer_gives_the_release_and_this_systems_installer() {
        let digest = "0719c06b2262e1195f4be754b5981b23ce19e5e5d7bdbdb523e3981a2ae828d1";
        let json = format!(
            r#"{{"tag_name":"v0.3.0","html_url":"https://github.com/MichaelStetson/Regas-26/releases/tag/v0.3.0",
            "draft":false,"prerelease":false,"assets":[
            {{"name":"Regas-0.3.0-windows-arm64-setup.exe","size":5,"browser_download_url":"https://github.com/MichaelStetson/Regas-26/releases/download/v0.3.0/Regas-0.3.0-windows-arm64-setup.exe"}},
            {{"name":"Regas-0.3.0-windows-x64-setup.exe","size":14266508,"digest":"sha256:{digest}",
              "browser_download_url":"https://github.com/MichaelStetson/Regas-26/releases/download/v0.3.0/Regas-0.3.0-windows-x64-setup.exe"}}]}}"#
        );
        let r = parse_release(&json, Some("-windows-x64-setup.exe")).unwrap();
        assert_eq!(r.version.to_string(), "0.3.0");
        let a = r.setup.unwrap();
        assert_eq!(a.name, "Regas-0.3.0-windows-x64-setup.exe");
        assert_eq!(a.size, 14_266_508);
        assert_eq!(hex(&a.sha256.unwrap()), digest);
        // No installer for this system: the page alone.
        let r = parse_release(&json, None).unwrap();
        assert!(r.setup.is_none());
        // Files elsewhere are not taken; pre-releases are not offered.
        let elsewhere = json.replace(
            "https://github.com/MichaelStetson/Regas-26/releases/download/v0.3.0/Regas-0.3.0-windows-x64",
            "https://example.com/x64",
        );
        let r = parse_release(&elsewhere, Some("-windows-x64-setup.exe")).unwrap();
        assert!(r.setup.is_none());
        let pre = json.replace(r#""prerelease":false"#, r#""prerelease":true"#);
        assert!(parse_release(&pre, None).is_err());
        assert!(parse_release("{}", None).is_err());
        // Portable standalone Regas.exe fallback.
        let portable = format!(
            r#"{{"tag_name":"v2.0.2","html_url":"https://github.com/MichaelStetson/Regas-26/releases/tag/v2.0.2",
            "draft":false,"prerelease":false,"assets":[
            {{"name":"Regas.exe","size":60490000,"digest":"sha256:{digest}",
              "browser_download_url":"https://github.com/MichaelStetson/Regas-26/releases/download/v2.0.2/Regas.exe"}}]}}"#
        );
        let r = parse_release(&portable, Some("-windows-x64-setup.exe")).unwrap();
        assert_eq!(r.version.to_string(), "2.0.2");
        let a = r.setup.unwrap();
        assert_eq!(a.name, "Regas.exe");
        assert_eq!(hex(&a.sha256.unwrap()), digest);
        // Linux & macOS standalone binaries.
        let unix = format!(
            r#"{{"tag_name":"v2.0.3","html_url":"https://github.com/MichaelStetson/Regas-26/releases/tag/v2.0.3",
            "draft":false,"prerelease":false,"assets":[
            {{"name":"Regas-linux-x86_64","size":40000000,"digest":"sha256:{digest}",
              "browser_download_url":"https://github.com/MichaelStetson/Regas-26/releases/download/v2.0.3/Regas-linux-x86_64"}},
            {{"name":"Regas-macos-arm64","size":38000000,"digest":"sha256:{digest}",
              "browser_download_url":"https://github.com/MichaelStetson/Regas-26/releases/download/v2.0.3/Regas-macos-arm64"}}]}}"#
        );
        assert_eq!(
            parse_release(&unix, Some("Regas-linux-x86_64"))
                .unwrap()
                .setup
                .unwrap()
                .name,
            "Regas-linux-x86_64"
        );
        assert_eq!(
            parse_release(&unix, Some("Regas-macos-arm64"))
                .unwrap()
                .setup
                .unwrap()
                .name,
            "Regas-macos-arm64"
        );
    }

    #[test]
    fn a_file_matches_its_asset_by_size_and_checksum() {
        let dir = std::env::temp_dir().join(format!("bv-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("setup.exe");
        std::fs::write(&path, b"abc").unwrap();
        let mut asset = Asset {
            name: "setup.exe".into(),
            url: String::new(),
            size: 3,
            sha256: Some(sha256(b"abc")),
        };
        assert!(matches(&path, &asset));
        asset.sha256 = Some(sha256(b"abd"));
        assert!(!matches(&path, &asset));
        asset.sha256 = None;
        assert!(matches(&path, &asset));
        asset.size = 4;
        assert!(!matches(&path, &asset));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn calendar_versioning_orders_and_formats_cleanly() {
        let old = Version::parse("v2.0.11").unwrap();
        let dec1 = Version::parse("v26.12.1").unwrap();
        let dec12 = Version::parse("v26.12.12").unwrap();
        let jan1 = Version::parse("v27.01.1").unwrap();
        assert!(dec1.newer_than(&old));
        assert!(dec12.newer_than(&dec1));
        assert!(jan1.newer_than(&dec12));
        assert_eq!(dec1.to_string(), "26.12.1");
        assert_eq!(jan1.to_string(), "27.01.1");
    }
}
