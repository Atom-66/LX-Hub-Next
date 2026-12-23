//! Automatic update check, artifact selection, verified AppImage
//! self-update and rollback against the public GitHub Releases API and the
//! Tauri updater plugin.
//!
//! Network access happens after a short startup delay and periodically in the
//! background when `autoCheck` is enabled, or on explicit request. Failures
//! are reported with a precise, non-secret error code and a sanitized
//! diagnostic detail, never as a generic connection message.
//!
//! Two verified AppImage installation paths exist:
//! - GUI: `tauri-plugin-updater` performs signature verification, download and
//!   install (`UpdateManager::download_update` / `install_update`), with the
//!   endpoint pointing at the release's `latest.json` and the hardcoded
//!   [`UPDATER_PUBKEY`].
//! - Headless CLI (`--update-install`): the same release metadata, `latest.json`
//!   minisign signature, SHA-256 checksum and ELF checks are verified by the
//!   custom fallback in `install_update_with` because no Tauri app handle exists
//!   to drive the plugin. Package-manager installs never self-install.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use minisign_verify::{PublicKey, Signature};
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

/// Tauri event carrying the current [`UpdateStatus`] to the frontend.
pub const UPDATE_EVENT: &str = "lxhub://update";
/// Hardcoded minisign public key configured for `tauri-plugin-updater`.
pub const UPDATER_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDE0NzA1MzVBNDM4MzBBQjMKUldTekNvTkRXbE53Rk1ETUE2S0w5ekR2d01OWklVUW5pZ0JYTG5TODVlQmdsa2lDd0hkbTJTTTgK";
const AUTO_CHECK_DELAY: Duration = Duration::from_secs(5);
const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const PLUGIN_TARGET: &str = "linux-x86_64";
const LATEST_JSON_NAME: &str = "latest.json";
const UPDATES_DIR_NAME: &str = "updates";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_RELEASE_BODY: usize = 2 * 1024 * 1024;
const MAX_NOTES_CHARS: usize = 8_000;
const MAX_DETAIL_CHARS: usize = 400;
const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;
const LOG_MAX_BYTES: u64 = 256 * 1024;
const DEFAULT_API_BASE: &str = "https://api.github.com";
const MANIFEST_NAME: &str = "update-manifest.json";
const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";
const API_VERSION: &str = "2022-11-28";

/// Precise failure categories surfaced to the UI and written to diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    Offline(String),
    GithubUnavailable(String),
    RateLimited(String),
    InvalidRepository(String),
    NoReleases(String),
    TlsCertificate(String),
    InvalidResponse(String),
    NoCompatiblePackage(String),
    NoUpdaterManifest(String),
    SignatureInvalid(String),
    DownloadFailed(String),
    InstallFailed(String),
    RollbackUnavailable(String),
    Cancelled,
}

impl UpdateError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Offline(_) => "offline",
            Self::GithubUnavailable(_) => "github_unavailable",
            Self::RateLimited(_) => "rate_limited",
            Self::InvalidRepository(_) => "invalid_repository",
            Self::NoReleases(_) => "no_releases",
            Self::TlsCertificate(_) => "tls_certificate",
            Self::InvalidResponse(_) => "invalid_response",
            Self::NoCompatiblePackage(_) => "no_compatible_package",
            Self::NoUpdaterManifest(_) => "no_updater_manifest",
            Self::SignatureInvalid(_) => "signature_invalid",
            Self::DownloadFailed(_) => "download_failed",
            Self::InstallFailed(_) => "install_failed",
            Self::RollbackUnavailable(_) => "rollback_unavailable",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            Self::Offline(d)
            | Self::GithubUnavailable(d)
            | Self::RateLimited(d)
            | Self::InvalidRepository(d)
            | Self::NoReleases(d)
            | Self::TlsCertificate(d)
            | Self::InvalidResponse(d)
            | Self::NoCompatiblePackage(d)
            | Self::NoUpdaterManifest(d)
            | Self::SignatureInvalid(d)
            | Self::DownloadFailed(d)
            | Self::InstallFailed(d)
            | Self::RollbackUnavailable(d) => d,
            Self::Cancelled => "update download cancelled",
        }
    }

    fn log_label(&self) -> &'static str {
        self.code()
    }
}

/// Release channel selected in the update preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseChannel {
    #[default]
    Stable,
    Prerelease,
}

impl ReleaseChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Prerelease => "prerelease",
        }
    }
}

impl std::fmt::Display for ReleaseChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReleaseChannel {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "stable" => Ok(Self::Stable),
            "prerelease" => Ok(Self::Prerelease),
            other => Err(format!(
                "invalid update channel '{other}': expected 'stable' or 'prerelease'"
            )),
        }
    }
}

fn default_true() -> bool {
    true
}

/// Persistent update preferences stored in `$XDG_CONFIG_HOME/lx-hub/updates.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePreferences {
    #[serde(default = "default_true")]
    pub auto_check: bool,
    #[serde(default)]
    pub auto_download: bool,
    #[serde(default)]
    pub auto_install: bool,
    #[serde(default)]
    pub channel: ReleaseChannel,
}

impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            auto_check: true,
            auto_download: false,
            auto_install: false,
            channel: ReleaseChannel::Stable,
        }
    }
}

/// Download/install progress published to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: Option<f64>,
}

impl UpdateProgress {
    fn new(downloaded: u64, total: Option<u64>) -> Self {
        let percent = total
            .filter(|t| *t > 0)
            .map(|t| ((downloaded as f64 / t as f64) * 100.0).clamp(0.0, 100.0));
        Self {
            downloaded,
            total,
            percent,
        }
    }
}

/// Full update state shown by the in-app banner and update card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// `idle`, `checking`, `available`, `downloading`, `verifying`, `installing`,
    /// `downloaded`, `installed_restart_required`, `up_to_date`, `failed`,
    /// `cancelled` or `rolling_back`.
    pub phase: String,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub install_method: String,
    pub can_install: bool,
    pub update_command: Option<String>,
    pub asset_name: Option<String>,
    pub can_restart: bool,
    pub error_code: Option<String>,
    pub error_detail: Option<String>,
    pub progress: UpdateProgress,
    pub prefs: UpdatePreferences,
    pub rollback_available: bool,
    pub rollback_version: Option<String>,
}

/// Backwards-compatible name used by older call sites and CLI consumers.
pub type UpdateCheckView = UpdateStatus;

/// How this copy of LX-Hub was installed; drives artifact selection and the
/// update instructions shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallMethod {
    AppImage(PathBuf),
    /// Official native Arch package (`lx-hub-next` .pkg.tar.zst) installed by
    /// the curl installer / pacman.
    Arch,
    Deb,
    Rpm,
    Aur,
    SourceInstaller,
    DevBuild,
    Unknown,
}

impl InstallMethod {
    pub fn label(&self) -> &'static str {
        match self {
            Self::AppImage(_) => "appimage",
            Self::Arch => "arch",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Aur => "aur",
            Self::SourceInstaller => "source",
            Self::DevBuild => "dev",
            Self::Unknown => "manual",
        }
    }

    fn asset_variant(&self) -> Option<&'static str> {
        match self {
            Self::AppImage(_) => Some("linux_appimage"),
            Self::Arch => Some("linux_arch"),
            Self::Deb => Some("linux_deb"),
            Self::Rpm => Some("linux_rpm"),
            Self::SourceInstaller | Self::DevBuild => Some("source"),
            Self::Aur | Self::Unknown => None,
        }
    }

    fn can_self_install(&self) -> bool {
        matches!(self, Self::AppImage(_) | Self::Arch | Self::Deb | Self::Rpm)
    }

    /// Whether the update is installed through the system package manager
    /// from a verified release package downloaded into the user cache.
    fn is_native_package(&self) -> bool {
        matches!(self, Self::Arch | Self::Deb | Self::Rpm)
    }
}

#[derive(Debug, Clone, Deserialize)]
struct Release {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct ReleaseAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    url: String,
    #[serde(default)]
    browser_download_url: String,
}

impl ReleaseAsset {
    fn download_url(&self) -> &str {
        if !self.browser_download_url.trim().is_empty() {
            &self.browser_download_url
        } else {
            &self.url
        }
    }
}

/// Update manifest published with each GitHub Release.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    pub tag: String,
    #[serde(default)]
    pub artifacts: Vec<ManifestArtifact>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestArtifact {
    pub filename: String,
    pub os: String,
    pub arch: String,
    pub variant: String,
    pub sha256: String,
    pub size: u64,
    /// Optional minisign signature (base64 `.sig` contents) published for this artifact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

#[derive(Debug, Clone)]
struct SelectedAsset {
    name: String,
    url: String,
    size: Option<u64>,
    sha256: Option<String>,
}

#[derive(Debug)]
struct SelectedRelease {
    version: semver::Version,
    release: Release,
}

fn empty_view(
    phase: &str,
    current: &str,
    method: &InstallMethod,
    prefs: &UpdatePreferences,
) -> UpdateStatus {
    let (rollback_available, rollback_version) = rollback_info(method);
    UpdateStatus {
        phase: phase.into(),
        current_version: current.into(),
        latest_version: None,
        release_url: None,
        release_name: None,
        release_notes: None,
        published_at: None,
        install_method: method.label().into(),
        can_install: false,
        update_command: update_command_for(method, None),
        asset_name: None,
        can_restart: false,
        error_code: None,
        error_detail: None,
        progress: UpdateProgress::default(),
        prefs: prefs.clone(),
        rollback_available,
        rollback_version,
    }
}

fn failed_view(
    current: &str,
    method: &InstallMethod,
    prefs: &UpdatePreferences,
    error: &UpdateError,
) -> UpdateStatus {
    let mut view = empty_view("failed", current, method, prefs);
    view.error_code = Some(error.code().into());
    view.error_detail = Some(error.detail().into());
    view
}

fn sanitize_detail(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > MAX_DETAIL_CHARS {
        let mut out: String = collapsed.chars().take(MAX_DETAIL_CHARS).collect();
        out.push('…');
        out
    } else {
        collapsed
    }
}

fn truncate_notes(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() > MAX_NOTES_CHARS {
        let mut out: String = trimmed.chars().take(MAX_NOTES_CHARS).collect();
        out.push_str("\n…");
        Some(out)
    } else {
        Some(trimmed.to_string())
    }
}

// ---------------------------------------------------------------------------
// Repository URL and API URL handling
// ---------------------------------------------------------------------------

/// Validates the canonical GitHub repository URL and extracts `(owner, repo)`.
pub fn parse_repository(repo_url: &str) -> Result<(String, String), UpdateError> {
    let trimmed = repo_url.trim().trim_end_matches('/');
    let path = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("github.com/"))
        .ok_or_else(|| {
            UpdateError::InvalidRepository(format!(
                "repository URL is not a GitHub repository: {}",
                sanitize_detail(repo_url)
            ))
        })?;
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() != 2 {
        return Err(UpdateError::InvalidRepository(format!(
            "repository URL must point to owner/repository: {}",
            sanitize_detail(repo_url)
        )));
    }
    let valid = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !valid(segments[0]) || !valid(segments[1]) {
        return Err(UpdateError::InvalidRepository(format!(
            "invalid GitHub owner or repository name: {}",
            sanitize_detail(repo_url)
        )));
    }
    Ok((segments[0].to_string(), segments[1].to_string()))
}

/// Builds the GitHub Releases list API URL (includes prereleases, unlike
/// `/releases/latest` which returns 404 when a repository has no release).
#[cfg(test)]
pub fn releases_api_url(repo_url: &str) -> Result<String, UpdateError> {
    releases_api_url_with_base(repo_url, &api_base())
}

fn releases_api_url_with_base(repo_url: &str, base: &str) -> Result<String, UpdateError> {
    let (owner, repo) = parse_repository(repo_url)?;
    Ok(format!(
        "{}/repos/{owner}/{repo}/releases?per_page=50",
        base.trim_end_matches('/')
    ))
}

fn api_base() -> String {
    std::env::var("LXHUB_GITHUB_API_BASE")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_API_BASE.to_string())
}

// ---------------------------------------------------------------------------
// SemVer parsing and release selection
// ---------------------------------------------------------------------------

/// Parses a tag such as `v0.1.3` or `1.0.0-rc.1` into SemVer.
pub fn parse_tag_version(tag: &str) -> Option<semver::Version> {
    let trimmed = tag.trim();
    let version = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    semver::Version::parse(version).ok()
}

fn is_prerelease(version: &semver::Version) -> bool {
    !version.pre.is_empty()
}

/// Picks the highest eligible published release. Drafts are always ignored;
/// the `stable` channel ignores prereleases, while `prerelease` considers both
/// stable and prerelease versions and picks the highest SemVer.
fn select_release(
    _current: &semver::Version,
    releases: Vec<Release>,
    channel: ReleaseChannel,
) -> Result<SelectedRelease, UpdateError> {
    let published = releases
        .into_iter()
        .filter(|r| !r.draft && !r.tag_name.trim().is_empty())
        .collect::<Vec<_>>();
    if published.is_empty() {
        return Err(UpdateError::NoReleases(
            "repository has no published GitHub Releases".into(),
        ));
    }

    let allow_prerelease = channel == ReleaseChannel::Prerelease;
    let mut best: Option<SelectedRelease> = None;
    let mut saw_valid_tag = false;
    for release in published {
        let Some(version) = parse_tag_version(&release.tag_name) else {
            continue;
        };
        saw_valid_tag = true;
        if (release.prerelease || is_prerelease(&version)) && !allow_prerelease {
            continue;
        }
        let replace = best
            .as_ref()
            .map(|candidate| version.cmp(&candidate.version) == Ordering::Greater)
            .unwrap_or(true);
        if replace {
            best = Some(SelectedRelease { version, release });
        }
    }
    let Some(selected) = best else {
        if !saw_valid_tag {
            return Err(UpdateError::InvalidResponse(
                "published releases have no valid SemVer tag".into(),
            ));
        }
        return Err(UpdateError::NoReleases(
            "no stable published release is available for this version".into(),
        ));
    };
    Ok(selected)
}

fn release_api_payload(payload: &str) -> Result<Vec<Release>, UpdateError> {
    let trimmed = payload.trim_start();
    if trimmed.starts_with('<') {
        return Err(UpdateError::InvalidResponse(
            "GitHub API returned HTML instead of JSON".into(),
        ));
    }
    let releases: Vec<Release> = serde_json::from_str(payload).map_err(|err| {
        UpdateError::InvalidResponse(format!("invalid GitHub Releases JSON: {err}"))
    })?;
    Ok(releases)
}

// ---------------------------------------------------------------------------
// Installation method detection and artifact selection
// ---------------------------------------------------------------------------

fn current_arch() -> &'static str {
    std::env::consts::ARCH
}

fn normalize_arch(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "amd64" | "x86_64" | "x64" => "x86_64".into(),
        "arm64" | "aarch64" => "aarch64".into(),
        other => other.to_string(),
    }
}

fn detect_install_method() -> InstallMethod {
    if let Ok(appimage) = std::env::var("APPIMAGE")
        && !appimage.trim().is_empty()
    {
        return InstallMethod::AppImage(PathBuf::from(appimage));
    }
    let exe = std::env::current_exe().ok();
    if let Ok(override_method) = std::env::var("LXHUB_INSTALL_METHOD") {
        match override_method.trim() {
            "deb" => return InstallMethod::Deb,
            "rpm" => return InstallMethod::Rpm,
            "arch" | "pacman" | "pkg" => return InstallMethod::Arch,
            "aur" => return InstallMethod::Aur,
            "source" => return InstallMethod::SourceInstaller,
            "dev" => return InstallMethod::DevBuild,
            "appimage" => {
                if let Some(path) = exe {
                    return InstallMethod::AppImage(path);
                }
            }
            _ => {}
        }
    }
    let Some(exe) = exe else {
        return InstallMethod::Unknown;
    };
    let exe_str = exe.to_string_lossy();
    if exe_str.ends_with(".AppImage") {
        return InstallMethod::AppImage(exe);
    }
    if exe_str.contains("/target/") || exe_str.contains("/.worktrees/") {
        return InstallMethod::DevBuild;
    }
    if exe_str.starts_with("/usr/local/bin/") {
        return InstallMethod::SourceInstaller;
    }
    if exe_str.starts_with("/usr/bin/") {
        if let Ok(entries) = fs::read_dir("/var/lib/pacman/local") {
            let mut aur_installed = false;
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                // The official release package installed by `install.sh`
                // (`pacman -U lx-hub-next-<ver>-1-x86_64.pkg.tar.zst`).
                if name.starts_with("lx-hub-next-") {
                    return InstallMethod::Arch;
                }
                if name.starts_with("lxhub-git-")
                    || name.starts_with("lxhub-")
                    || name.starts_with("lx-hub-")
                {
                    aur_installed = true;
                }
            }
            if aur_installed {
                return InstallMethod::Aur;
            }
        }
        for pkg in [
            "lx-hub-next",
            "lx-hub",
            "lxhub",
            "lxhub-gui",
            "pl.atomicmc.lxhub",
        ] {
            if Path::new(&format!("/var/lib/dpkg/info/{pkg}.list")).exists() {
                return InstallMethod::Deb;
            }
        }
        if Path::new("/var/lib/rpm").exists() {
            return InstallMethod::Rpm;
        }
    }
    InstallMethod::Unknown
}

fn update_command_for(method: &InstallMethod, asset_name: Option<&str>) -> Option<String> {
    match method {
        InstallMethod::AppImage(_) => None,
        InstallMethod::Arch => Some(match asset_name {
            Some(name) => format!("sudo pacman -U ./{name}"),
            None => "sudo pacman -U ./lx-hub-next-<version>-1-x86_64.pkg.tar.zst".into(),
        }),
        InstallMethod::Deb => Some(match asset_name {
            Some(name) => format!("sudo apt install ./{name}"),
            None => "sudo apt install ./LX-Hub-Next_<version>_amd64.deb".into(),
        }),
        InstallMethod::Rpm => Some(match asset_name {
            Some(name) => format!("sudo dnf install ./{name}"),
            None => "sudo dnf install ./LX-Hub-Next-<version>-1.x86_64.rpm".into(),
        }),
        InstallMethod::Aur => Some("yay -S lxhub-git".into()),
        InstallMethod::SourceInstaller => Some("git pull && ./install.sh".into()),
        InstallMethod::DevBuild => Some("git pull && cargo build --release --workspace".into()),
        InstallMethod::Unknown => Some("Download the package from the release page".into()),
    }
}

fn checksum_of_asset(map: &HashMap<String, String>, name: &str) -> Option<String> {
    map.get(name).map(|v| v.to_ascii_lowercase())
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|c| c.is_ascii_hexdigit())
}

fn archive_matches_arch(name: &str, arch: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let arch = normalize_arch(arch);
    let tokens: &[&str] = match arch.as_str() {
        "x86_64" => &["x86_64", "amd64", "x64"],
        "aarch64" => &["aarch64", "arm64"],
        _ => &[],
    };
    tokens.iter().any(|token| lower.contains(token))
}

fn asset_matches_extension(name: &str, variant: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match variant {
        "linux_appimage" => lower.ends_with(".appimage"),
        "linux_deb" => lower.ends_with(".deb"),
        "linux_rpm" => lower.ends_with(".rpm"),
        "source" => lower.ends_with("-src.tar.gz") || lower.ends_with(".tar.gz"),
        _ => false,
    }
}

fn select_asset_from_manifest(
    manifest: &UpdateManifest,
    release: &Release,
    variant: &str,
    arch: &str,
) -> Result<SelectedAsset, UpdateError> {
    let expected_arch = normalize_arch(arch);
    let artifact = manifest
        .artifacts
        .iter()
        .find(|artifact| {
            artifact.os.trim().eq_ignore_ascii_case("linux")
                && normalize_arch(&artifact.arch) == expected_arch
                && artifact.variant.trim() == variant
        })
        .ok_or_else(|| {
            UpdateError::NoCompatiblePackage(format!(
                "release {} has no {variant} package for linux/{arch}",
                release.tag_name
            ))
        })?;
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == artifact.filename)
        .ok_or_else(|| {
            UpdateError::NoCompatiblePackage(format!(
                "update manifest lists {} but the release does not contain it",
                artifact.filename
            ))
        })?;
    let url = asset.download_url().to_string();
    if url.trim().is_empty() {
        return Err(UpdateError::InvalidResponse(format!(
            "release asset {} has no download URL",
            asset.name
        )));
    }
    let sha = artifact.sha256.trim().to_ascii_lowercase();
    if !valid_sha256(&sha) {
        return Err(UpdateError::InvalidResponse(format!(
            "update manifest has an invalid sha256 for {}",
            artifact.filename
        )));
    }
    if asset.size > 0 && artifact.size > 0 && asset.size != artifact.size {
        return Err(UpdateError::InvalidResponse(format!(
            "release asset {} size disagrees with update manifest",
            artifact.filename
        )));
    }
    let size = if artifact.size > 0 {
        Some(artifact.size)
    } else if asset.size > 0 {
        Some(asset.size)
    } else {
        None
    };
    Ok(SelectedAsset {
        name: asset.name.clone(),
        url,
        size,
        sha256: Some(sha),
    })
}

fn select_asset_by_name(
    release: &Release,
    variant: &str,
    arch: &str,
    checksums: &HashMap<String, String>,
) -> Result<SelectedAsset, UpdateError> {
    let candidates: Vec<&ReleaseAsset> = release
        .assets
        .iter()
        .filter(|asset| asset_matches_extension(&asset.name, variant))
        .collect();
    if candidates.is_empty() {
        return Err(UpdateError::NoCompatiblePackage(format!(
            "release {} has no {variant} package",
            release.tag_name
        )));
    }
    let arch_matched: Vec<&ReleaseAsset> = candidates
        .iter()
        .copied()
        .filter(|asset| archive_matches_arch(&asset.name, arch))
        .collect();
    let chosen = if !arch_matched.is_empty() {
        arch_matched
    } else if candidates.len() == 1 {
        candidates
    } else {
        return Err(UpdateError::NoCompatiblePackage(format!(
            "release {} has no {variant} package for architecture {arch}",
            release.tag_name
        )));
    };
    let asset = if variant == "source" {
        chosen
            .iter()
            .copied()
            .find(|asset| asset.name.to_ascii_lowercase().ends_with("-src.tar.gz"))
            .unwrap_or(chosen[0])
    } else {
        chosen[0]
    };
    let url = asset.download_url().to_string();
    if url.trim().is_empty() {
        return Err(UpdateError::InvalidResponse(format!(
            "release asset {} has no download URL",
            asset.name
        )));
    }
    Ok(SelectedAsset {
        name: asset.name.clone(),
        url,
        size: (asset.size > 0).then_some(asset.size),
        sha256: checksum_of_asset(checksums, &asset.name),
    })
}

fn parse_checksums(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        if valid_sha256(hash) {
            map.insert(
                name.trim_start_matches('*').to_string(),
                hash.to_ascii_lowercase(),
            );
        }
    }
    map
}

// ---------------------------------------------------------------------------
// HTTP error classification
// ---------------------------------------------------------------------------

fn api_message(body: &str) -> String {
    #[derive(Deserialize)]
    struct ApiError {
        message: Option<String>,
    }
    match serde_json::from_str::<ApiError>(body) {
        Ok(parsed) => parsed.message.unwrap_or_default(),
        Err(_) => body.trim().chars().take(120).collect(),
    }
}

fn classify_http(status: u16, headers: &HeaderMap, body: &str) -> UpdateError {
    let message = sanitize_detail(&api_message(body));
    let remaining = headers
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok());
    let reset = headers
        .get("x-ratelimit-reset")
        .and_then(|v| v.to_str().ok());
    let lowered_body = body.to_ascii_lowercase();
    match status {
        403 | 429 => {
            if status == 429 || remaining == Some("0") || lowered_body.contains("rate limit") {
                let when = reset
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(|epoch| format!(" (resets at unix {epoch})"))
                    .unwrap_or_default();
                UpdateError::RateLimited(format!(
                    "GitHub API rate limit exceeded (HTTP {status}){when}"
                ))
            } else {
                let suffix = if message.is_empty() {
                    String::new()
                } else {
                    format!(": {message}")
                };
                UpdateError::GithubUnavailable(format!(
                    "GitHub API refused the request (HTTP {status}){suffix}"
                ))
            }
        }
        404 => UpdateError::InvalidRepository(
            "GitHub repository or releases endpoint not found (HTTP 404); check the repository address"
                .into(),
        ),
        500..=599 => UpdateError::GithubUnavailable(format!(
            "GitHub API is unavailable (HTTP {status})"
        )),
        300..=399 => UpdateError::GithubUnavailable(format!(
            "GitHub API returned an unexpected redirect (HTTP {status})"
        )),
        200..=299 => UpdateError::InvalidResponse(format!(
            "unexpected HTTP {status} while expecting a JSON error"
        )),
        _ => {
            let suffix = if message.is_empty() {
                String::new()
            } else {
                format!(": {message}")
            };
            UpdateError::InvalidResponse(format!(
                "GitHub API returned an unexpected HTTP {status}{suffix}"
            ))
        }
    }
}

fn classify_reqwest_message(message: &str, is_timeout: bool, is_connect: bool) -> UpdateError {
    let lower = message.to_ascii_lowercase();
    let tls_markers = [
        "certificate",
        "unknownissuer",
        "webpki",
        "invalid peer certificate",
        "tls alert",
        "handshake failure",
        "unknown ca",
        "bad certificate",
        "ssl",
    ];
    if tls_markers.iter().any(|marker| lower.contains(marker)) {
        return UpdateError::TlsCertificate(sanitize_detail(message));
    }
    if is_timeout
        || lower.contains("timed out")
        || lower.contains("dns")
        || lower.contains("failed to lookup")
        || lower.contains("connection refused")
        || lower.contains("network is unreachable")
        || lower.contains("no route to host")
        || lower.contains("connection reset")
        || (is_connect && lower.contains("connect"))
        || lower.contains("error sending request")
    {
        return UpdateError::Offline(sanitize_detail(message));
    }
    if lower.contains("redirect") {
        return UpdateError::GithubUnavailable(sanitize_detail(message));
    }
    UpdateError::Offline(sanitize_detail(message))
}

fn classify_reqwest(err: &reqwest::Error) -> UpdateError {
    let mut message = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    classify_reqwest_message(&message, err.is_timeout(), err.is_connect())
}

// ---------------------------------------------------------------------------
// Diagnostics log (no secrets, bounded size)
// ---------------------------------------------------------------------------

fn log_update(line: &str) {
    eprintln!("lx-hub update: {line}");
    let Some(dir) = crate::audio::config_dir() else {
        return;
    };
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("update.log");
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() > LOG_MAX_BYTES
    {
        let rotated = dir.join("update.log.1");
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(&path, &rotated);
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{timestamp} {line}");
    }
}

// ---------------------------------------------------------------------------
// Client / fetching
// ---------------------------------------------------------------------------

fn build_client(current: &str, timeout: Duration) -> Result<reqwest::Client, UpdateError> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent(format!(
            "{}/{} (+{})",
            lxhub_core::APP_NAME,
            current,
            lxhub_core::REPO_URL
        ))
        .build()
        .map_err(|err| UpdateError::InvalidResponse(format!("cannot build HTTP client: {err}")))
}

async fn fetch_bytes(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<(u16, HeaderMap, Vec<u8>), UpdateError> {
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", API_VERSION)
        .send()
        .await
        .map_err(|err| classify_reqwest(&err))?;
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    if !(200..300).contains(&status) {
        let body = response.text().await.unwrap_or_default();
        return Err(classify_http(status, &headers, &body));
    }
    if let Some(len) = response.content_length()
        && len as usize > max_bytes
    {
        return Err(UpdateError::InvalidResponse(format!(
            "GitHub response is too large ({len} bytes)"
        )));
    }
    let body = response.bytes().await.map_err(|err| {
        let mut message = err.to_string();
        let mut source = std::error::Error::source(&err);
        while let Some(cause) = source {
            message.push_str(": ");
            message.push_str(&cause.to_string());
            source = cause.source();
        }
        classify_reqwest_message(&message, err.is_timeout(), err.is_connect())
    })?;
    if body.len() > max_bytes {
        return Err(UpdateError::InvalidResponse(format!(
            "GitHub response is too large ({} bytes)",
            body.len()
        )));
    }
    Ok((status, headers, body.to_vec()))
}

async fn fetch_releases(
    client: &reqwest::Client,
    repo_url: &str,
    api_base: &str,
) -> Result<Vec<Release>, UpdateError> {
    let url = releases_api_url_with_base(repo_url, api_base)?;
    let (status, headers, body) = fetch_bytes(client, &url, MAX_RELEASE_BODY).await?;
    if !(200..300).contains(&status) {
        let text = String::from_utf8_lossy(&body);
        return Err(classify_http(status, &headers, &text));
    }
    let text = String::from_utf8(body).map_err(|_| {
        UpdateError::InvalidResponse("GitHub Releases payload is not valid UTF-8".into())
    })?;
    let releases = release_api_payload(&text)?;
    log_update(&format!(
        "checked {url}: HTTP {status}, {} release(s)",
        releases.len()
    ));
    Ok(releases)
}

async fn fetch_manifest(
    client: &reqwest::Client,
    release: &Release,
) -> Result<Option<UpdateManifest>, UpdateError> {
    let Some(asset) = release
        .assets
        .iter()
        .find(|asset| asset.name == MANIFEST_NAME)
    else {
        return Ok(None);
    };
    let url = asset.download_url();
    if url.trim().is_empty() {
        return Err(UpdateError::InvalidResponse(
            "update-manifest.json has no download URL".into(),
        ));
    }
    let (_, _, body) = fetch_bytes(client, url, 512 * 1024).await?;
    let text = String::from_utf8(body).map_err(|_| {
        UpdateError::InvalidResponse("update-manifest.json is not valid UTF-8".into())
    })?;
    let manifest: UpdateManifest = serde_json::from_str(&text).map_err(|err| {
        UpdateError::InvalidResponse(format!("invalid update-manifest.json: {err}"))
    })?;
    Ok(Some(manifest))
}

async fn fetch_checksums(
    client: &reqwest::Client,
    release: &Release,
) -> Result<HashMap<String, String>, UpdateError> {
    let Some(asset) = release
        .assets
        .iter()
        .find(|asset| asset.name == CHECKSUMS_NAME)
    else {
        return Ok(HashMap::new());
    };
    let url = asset.download_url();
    if url.trim().is_empty() {
        return Ok(HashMap::new());
    }
    let (_, _, body) = fetch_bytes(client, url, 256 * 1024).await?;
    Ok(parse_checksums(&String::from_utf8_lossy(&body)))
}

async fn resolve_asset(
    client: &reqwest::Client,
    method: &InstallMethod,
    arch: &str,
    release: &Release,
    manifest: Option<&UpdateManifest>,
) -> Result<SelectedAsset, UpdateError> {
    let variant = method.asset_variant().ok_or_else(|| {
        UpdateError::NoCompatiblePackage(format!(
            "installation type '{}' updates through its package manager",
            method.label()
        ))
    })?;
    if let Some(manifest) = manifest {
        select_asset_from_manifest(manifest, release, variant, arch)
    } else {
        let checksums = fetch_checksums(client, release).await?;
        select_asset_by_name(release, variant, arch, &checksums)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatestJson {
    pub version: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub pub_date: Option<String>,
    #[serde(default)]
    pub platforms: HashMap<String, LatestPlatform>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatestPlatform {
    pub signature: String,
    pub url: String,
}

/// Resolved installation metadata for the selected release.
#[derive(Debug, Clone)]
struct SelectedInstall {
    version: String,
    latest_json_url: Option<String>,
    asset_name: Option<String>,
    asset_sha256: Option<String>,
    asset: Option<SelectedAsset>,
    notes: Option<String>,
    release_url: Option<String>,
    release_name: Option<String>,
    published_at: Option<String>,
}

struct CheckOutcome {
    status: UpdateStatus,
    selected: Option<SelectedInstall>,
}

/// Core check implementation with explicit client, version, repository, API
/// base and install method so unit and live tests exercise the real path.
async fn check_detailed(
    client: &reqwest::Client,
    current: &str,
    repo_url: &str,
    api_base: &str,
    method: &InstallMethod,
    prefs: &UpdatePreferences,
) -> CheckOutcome {
    let fallback_error = |error: &UpdateError| CheckOutcome {
        status: failed_view(current, method, prefs, error),
        selected: None,
    };
    let current_version = match semver::Version::parse(current) {
        Ok(version) => version,
        Err(err) => {
            let error = UpdateError::InvalidResponse(format!(
                "installed version '{current}' is not valid SemVer: {err}"
            ));
            log_update(&format!(
                "check failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            return fallback_error(&error);
        }
    };
    let result: Result<CheckOutcome, UpdateError> = async {
        let releases = fetch_releases(client, repo_url, api_base).await?;
        let selected = select_release(&current_version, releases, prefs.channel)?;
        let latest = selected.version.to_string();
        let newer = selected.version.cmp(&current_version) == Ordering::Greater;
        let release = selected.release;
        let release_url = (!release.html_url.trim().is_empty()).then(|| release.html_url.clone());
        let release_name = release
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let notes = truncate_notes(release.body.as_deref().unwrap_or(""));
        let published_at = release
            .published_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if !newer {
            let mut view = empty_view("up_to_date", current, method, prefs);
            view.latest_version = Some(latest);
            view.release_url = release_url;
            view.release_name = release_name;
            view.release_notes = notes;
            view.published_at = published_at;
            log_update(&format!(
                "{repo_url}: up to date (current {current}, latest {})",
                view.latest_version.as_deref().unwrap_or("-")
            ));
            return Ok(CheckOutcome {
                status: view,
                selected: None,
            });
        }

        let manifest = if method.asset_variant().is_some() {
            fetch_manifest(client, &release).await?
        } else {
            None
        };
        if let Some(manifest) = manifest.as_ref() {
            if manifest.version != latest {
                return Err(UpdateError::InvalidResponse(format!(
                    "update manifest version {} does not match release {latest}",
                    manifest.version
                )));
            }
            let expected_tag = release.tag_name.trim();
            if !manifest.tag.is_empty() && manifest.tag != expected_tag {
                return Err(UpdateError::InvalidResponse(format!(
                    "update manifest tag {} does not match release {expected_tag}",
                    manifest.tag
                )));
            }
        }
        let asset = if method.asset_variant().is_some() {
            Some(resolve_asset(client, method, current_arch(), &release, manifest.as_ref()).await?)
        } else {
            // Package-manager installations (AUR, unmanaged) have no bundled
            // release asset to download; they still need the update
            // notification and the correct package-manager command.
            None
        };
        let asset_name = asset.as_ref().map(|asset| asset.name.clone());
        let update_command = update_command_for(method, asset_name.as_deref());
        let latest_json_url = release
            .assets
            .iter()
            .find(|entry| entry.name == LATEST_JSON_NAME && !entry.download_url().trim().is_empty())
            .map(|entry| entry.download_url().to_string());
        let has_signature_asset = asset_name.as_ref().is_some_and(|name| {
            release.assets.iter().any(|entry| {
                entry.name == format!("{name}.sig") && !entry.download_url().trim().is_empty()
            })
        });
        let has_sha256 = asset
            .as_ref()
            .and_then(|asset| asset.sha256.as_ref())
            .is_some();
        // AppImage updates are verified through the signed latest.json +
        // minisign signature. Native packages installed by the curl installer
        // (Arch .pkg.tar.zst, .deb, .rpm) are verified by SHA-256 from the
        // release update-manifest/SHA256SUMS and installed through pkexec.
        let can_install = match method {
            InstallMethod::AppImage(_) => {
                has_sha256 && latest_json_url.is_some() && has_signature_asset
            }
            InstallMethod::Arch | InstallMethod::Deb | InstallMethod::Rpm => has_sha256,
            InstallMethod::Aur
            | InstallMethod::SourceInstaller
            | InstallMethod::DevBuild
            | InstallMethod::Unknown => false,
        };
        let mut view = empty_view("available", current, method, prefs);
        view.latest_version = Some(latest.clone());
        view.release_url = release_url.clone();
        view.release_name = release_name.clone();
        view.release_notes = notes
            .clone()
            .or_else(|| manifest.as_ref().and_then(|m| m.notes.clone()));
        view.published_at = published_at.clone();
        view.can_install = can_install;
        view.update_command = update_command;
        view.asset_name = asset_name.clone();
        let selected_install = SelectedInstall {
            version: latest.clone(),
            latest_json_url,
            asset_name: asset_name.clone(),
            asset_sha256: asset.as_ref().and_then(|a| a.sha256.clone()),
            asset: asset.clone(),
            notes: view.release_notes.clone(),
            release_url: release_url.clone(),
            release_name: release_name.clone(),
            published_at: published_at.clone(),
        };
        log_update(&format!(
            "{repo_url}: update available {current} -> {latest} ({} / {}, asset {})",
            method.label(),
            current_arch(),
            asset_name.as_deref().unwrap_or("package-manager")
        ));
        Ok(CheckOutcome {
            status: view,
            selected: Some(selected_install),
        })
    }
    .await;

    match result {
        Ok(outcome) => outcome,
        Err(error) => {
            log_update(&format!(
                "check failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            fallback_error(&error)
        }
    }
}

async fn check_with(
    client: &reqwest::Client,
    current: &str,
    repo_url: &str,
    api_base: &str,
    method: &InstallMethod,
    prefs: &UpdatePreferences,
) -> UpdateStatus {
    check_detailed(client, current, repo_url, api_base, method, prefs)
        .await
        .status
}

/// Fetches the latest published release on demand (headless CLI path).
pub async fn check_for_updates() -> UpdateCheckView {
    let current = env!("CARGO_PKG_VERSION");
    let method = detect_install_method();
    let prefs = load_preferences_or_default();
    let client = match build_client(current, CHECK_TIMEOUT) {
        Ok(client) => client,
        Err(error) => {
            log_update(&format!(
                "check failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            return failed_view(current, &method, &prefs, &error);
        }
    };
    let mut status = check_with(
        &client,
        current,
        lxhub_core::REPO_URL,
        &api_base(),
        &method,
        &prefs,
    )
    .await;
    refresh_rollback_fields(&mut status, &method);
    status
}

// ---------------------------------------------------------------------------
// Safe AppImage download and replacement
// ---------------------------------------------------------------------------

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

fn temp_download_path(target: &Path) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "lxhub.AppImage".into());
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    parent.join(format!(".{name}.update-{pid}-{nanos}.part"))
}

#[cfg(test)]
async fn download_and_replace_appimage(
    client: &reqwest::Client,
    asset: &SelectedAsset,
    target: &Path,
) -> Result<(), UpdateError> {
    let expected_sha = asset.sha256.as_deref().ok_or_else(|| {
        UpdateError::InstallFailed(format!(
            "no SHA-256 checksum is published for {}",
            asset.name
        ))
    })?;
    if !valid_sha256(expected_sha) {
        return Err(UpdateError::InstallFailed(
            "published SHA-256 checksum is malformed".into(),
        ));
    }
    if asset.url.trim().is_empty() {
        return Err(UpdateError::DownloadFailed(
            "update asset has no download URL".into(),
        ));
    }
    let target = if target.is_symlink() || target.exists() {
        fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf())
    } else {
        target.to_path_buf()
    };
    if !target.parent().is_some_and(|p| p.is_dir()) {
        return Err(UpdateError::InstallFailed(format!(
            "target directory for {} is not writable or missing",
            target.display()
        )));
    }
    let temp = temp_download_path(&target);

    let result: Result<(), UpdateError> = async {
        let mut response = client
            .get(&asset.url)
            .header(reqwest::header::ACCEPT, "application/octet-stream")
            .send()
            .await
            .map_err(|err| {
                let err = classify_reqwest(&err);
                UpdateError::DownloadFailed(err.detail().to_string())
            })?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let headers = response.headers().clone();
            let body = response.text().await.unwrap_or_default();
            let err = classify_http(status, &headers, &body);
            return Err(UpdateError::DownloadFailed(format!(
                "asset download failed (HTTP {status}): {}",
                err.detail()
            )));
        }
        if let Some(len) = response.content_length()
            && len > MAX_ASSET_BYTES
        {
            return Err(UpdateError::DownloadFailed(format!(
                "update asset is unexpectedly large ({len} bytes)"
            )));
        }
        if let Some(expected_size) = asset.size
            && let Some(len) = response.content_length()
            && len != expected_size
        {
            return Err(UpdateError::DownloadFailed(format!(
                "asset size mismatch: expected {expected_size}, server reports {len}"
            )));
        }
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|err| {
                UpdateError::InstallFailed(format!(
                    "cannot create temporary download file {}: {err}",
                    temp.display()
                ))
            })?;
        let mut file = file;
        let mut hasher = Sha256::new();
        let mut written: u64 = 0;
        let mut first_chunk = true;
        loop {
            let chunk = response.chunk().await.map_err(|err| {
                let mut message = err.to_string();
                let mut source = std::error::Error::source(&err);
                while let Some(cause) = source {
                    message.push_str(": ");
                    message.push_str(&cause.to_string());
                    source = cause.source();
                }
                let classified =
                    classify_reqwest_message(&message, err.is_timeout(), err.is_connect());
                UpdateError::DownloadFailed(classified.detail().to_string())
            })?;
            let Some(chunk) = chunk else { break };
            if chunk.is_empty() {
                continue;
            }
            if first_chunk {
                first_chunk = false;
                if chunk.len() < 4 || &chunk[..4] != b"\x7fELF" {
                    return Err(UpdateError::DownloadFailed(
                        "downloaded file is not an ELF/AppImage binary".into(),
                    ));
                }
            }
            written += chunk.len() as u64;
            if written > MAX_ASSET_BYTES {
                return Err(UpdateError::DownloadFailed(format!(
                    "download exceeded {MAX_ASSET_BYTES} bytes"
                )));
            }
            hasher.update(&chunk);
            file.write_all(&chunk).map_err(|err| {
                UpdateError::InstallFailed(format!("cannot write update file: {err}"))
            })?;
        }
        file.sync_all().map_err(|err| {
            UpdateError::InstallFailed(format!("cannot flush update file: {err}"))
        })?;
        drop(file);
        if written == 0 {
            return Err(UpdateError::DownloadFailed(
                "downloaded update file is empty".into(),
            ));
        }
        if let Some(expected_size) = asset.size
            && written != expected_size
        {
            return Err(UpdateError::DownloadFailed(format!(
                "downloaded size mismatch: expected {expected_size}, got {written}"
            )));
        }
        let actual = hasher.finalize();
        let actual_hex = actual
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if actual_hex != expected_sha.to_ascii_lowercase() {
            return Err(UpdateError::DownloadFailed(format!(
                "SHA-256 mismatch for {} (expected {expected_sha}, got {actual_hex})",
                asset.name
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let permissions = fs::Permissions::from_mode(0o755);
            fs::set_permissions(&temp, permissions).map_err(|err| {
                UpdateError::InstallFailed(format!("cannot mark update executable: {err}"))
            })?;
        }
        fs::rename(&temp, &target).map_err(|err| {
            UpdateError::InstallFailed(format!(
                "cannot replace {} atomically: {err}",
                target.display()
            ))
        })?;
        Ok(())
    }
    .await;

    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    match &result {
        Ok(()) => log_update(&format!(
            "installed AppImage update {} -> {} (sha256 {})",
            target.display(),
            asset.name,
            expected_sha
        )),
        Err(error) => log_update(&format!(
            "install failed [{}]: {}",
            error.log_label(),
            error.detail()
        )),
    }
    result
}

/// Headless entry point: re-checks the release, verifies SHA-256 and the
/// minisign signature, backs up the running AppImage and replaces it
/// atomically. Configuration, profiles and all user data live outside the
/// AppImage and are never touched.
pub async fn install_update() -> UpdateCheckView {
    let prefs = load_preferences_or_default();
    install_update_headless_with(&prefs, UPDATER_PUBKEY).await
}

// ---------------------------------------------------------------------------
// Preferences persistence
// ---------------------------------------------------------------------------

/// Path of `updates.json` inside the same config directory as audio settings.
pub fn preferences_path() -> Option<PathBuf> {
    crate::audio::config_dir().map(|dir| dir.join("updates.json"))
}

/// Parses and validates update preferences JSON.
pub fn parse_preferences(text: &str) -> Result<UpdatePreferences, String> {
    let prefs: UpdatePreferences =
        serde_json::from_str(text).map_err(|err| format!("invalid update settings: {err}"))?;
    Ok(prefs)
}

/// Loads preferences from an explicit path; a missing file yields defaults.
pub fn load_preferences_from(path: &Path) -> Result<UpdatePreferences, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse_preferences(&text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(UpdatePreferences::default()),
        Err(err) => Err(format!("cannot read {}: {err}", path.display())),
    }
}

/// Loads persisted preferences, falling back to defaults when missing/corrupt.
pub fn load_preferences_or_default() -> UpdatePreferences {
    let Some(path) = preferences_path() else {
        return UpdatePreferences::default();
    };
    match load_preferences_from(&path) {
        Ok(prefs) => prefs,
        Err(err) => {
            log_update(&format!(
                "update settings unreadable, using defaults: {}",
                sanitize_detail(&err)
            ));
            UpdatePreferences::default()
        }
    }
}

/// Loads persisted preferences, surfacing read/parse errors to the caller.
pub fn load_preferences() -> Result<UpdatePreferences, String> {
    let Some(path) = preferences_path() else {
        return Ok(UpdatePreferences::default());
    };
    load_preferences_from(&path)
}

/// Saves preferences atomically to an explicit path.
pub fn save_preferences_to(path: &Path, prefs: &UpdatePreferences) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(prefs)
        .map_err(|err| format!("cannot encode update settings: {err}"))?;
    let tmp = path.with_extension(format!("json.{}.part", std::process::id()));
    let write_result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)
            .map_err(|err| format!("cannot write {}: {err}", tmp.display()))?;
        file.write_all(json.as_bytes())
            .map_err(|err| format!("cannot write {}: {err}", tmp.display()))?;
        file.write_all(b"\n")
            .map_err(|err| format!("cannot write {}: {err}", tmp.display()))?;
        file.sync_all()
            .map_err(|err| format!("cannot flush {}: {err}", tmp.display()))?;
        drop(file);
        fs::rename(&tmp, path)
            .map_err(|err| format!("cannot replace {}: {err}", path.display()))?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_result
}

/// Saves preferences atomically to `$XDG_CONFIG_HOME/lx-hub/updates.json`.
pub fn save_preferences(prefs: &UpdatePreferences) -> Result<(), String> {
    let path = preferences_path()
        .ok_or_else(|| "cannot locate the LX-Hub config directory (HOME is unset)".to_string())?;
    save_preferences_to(&path, prefs)
}

// ---------------------------------------------------------------------------
// AppImage backup and rollback
// ---------------------------------------------------------------------------

fn normalized_appimage_path(target: &Path) -> PathBuf {
    if target.exists() {
        fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf())
    } else {
        target.to_path_buf()
    }
}

/// Derives the sibling backup path for the currently running AppImage version.
pub fn backup_path_for(target: &Path, version: &str) -> PathBuf {
    let target = normalized_appimage_path(target);
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "LX-Hub-Next.AppImage".into());
    target
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{name}.lxhub-backup-{version}"))
}

fn backup_prefix(target: &Path) -> Option<String> {
    target
        .file_name()
        .map(|n| format!("{}.lxhub-backup-", n.to_string_lossy()))
}

/// Finds the newest valid backup sibling belonging to `target`.
pub fn find_rollback_backup(target: &Path) -> Option<(PathBuf, String)> {
    let target = normalized_appimage_path(target);
    let prefix = backup_prefix(&target)?;
    let parent = target.parent()?;
    let entries = fs::read_dir(parent).ok()?;
    let mut best: Option<(semver::Version, PathBuf, String)> = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(suffix) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Some(version) = parse_tag_version(suffix) else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() < 4 {
            continue;
        }
        if let Ok(file) = fs::File::open(&path) {
            use std::io::Read as _;
            let mut magic = [0u8; 4];
            let mut file = file;
            if file.read_exact(&mut magic).is_err() || &magic != b"\x7fELF" {
                continue;
            }
        } else {
            continue;
        }
        let replace = best
            .as_ref()
            .map(|(current, _, _)| version > *current)
            .unwrap_or(true);
        if replace {
            best = Some((version, path, suffix.to_string()));
        }
    }
    best.map(|(_, path, version)| (path, version))
}

fn rollback_info(method: &InstallMethod) -> (bool, Option<String>) {
    match method {
        InstallMethod::AppImage(target) => match find_rollback_backup(target) {
            Some((_, version)) => (true, Some(version)),
            None => (false, None),
        },
        _ => (false, None),
    }
}

fn refresh_rollback_fields(status: &mut UpdateStatus, method: &InstallMethod) {
    let (available, version) = rollback_info(method);
    status.rollback_available = available;
    status.rollback_version = version;
}

/// Copies the currently running AppImage to its versioned sibling backup.
pub fn create_appimage_backup(
    target: &Path,
    current_version: &str,
) -> Result<PathBuf, UpdateError> {
    let target = normalized_appimage_path(target);
    if !target.is_file() {
        return Err(UpdateError::InstallFailed(format!(
            "running AppImage {} is not a file",
            target.display()
        )));
    }
    let backup = backup_path_for(&target, current_version);
    let parent = backup.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(
        ".{}.{}.part",
        backup
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "backup".into()),
        std::process::id()
    ));
    let result = (|| -> Result<(), UpdateError> {
        fs::copy(&target, &tmp).map_err(|err| {
            UpdateError::InstallFailed(format!(
                "cannot back up {} to {}: {err}",
                target.display(),
                tmp.display()
            ))
        })?;
        if let Ok(file) = OpenOptions::new().write(true).open(&tmp) {
            let _ = file.sync_all();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).map_err(|err| {
                UpdateError::InstallFailed(format!("cannot mark backup executable: {err}"))
            })?;
        }
        fs::rename(&tmp, &backup).map_err(|err| {
            UpdateError::InstallFailed(format!(
                "cannot finalize backup {}: {err}",
                backup.display()
            ))
        })?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|()| {
        log_update(&format!(
            "backed up AppImage {} -> {}",
            target.display(),
            backup.display()
        ));
        backup
    })
}

/// Restores the newest sibling backup over the running AppImage atomically.
pub fn rollback_appimage(target: &Path) -> Result<(PathBuf, String), UpdateError> {
    let target_norm = normalized_appimage_path(target);
    let Some((backup, version)) = find_rollback_backup(&target_norm) else {
        return Err(UpdateError::RollbackUnavailable(format!(
            "no AppImage backup was found next to {}",
            target_norm.display()
        )));
    };
    if backup.parent() != target_norm.parent() {
        return Err(UpdateError::RollbackUnavailable(
            "backup file is not located beside the running AppImage".into(),
        ));
    }
    let Some(prefix) = backup_prefix(&target_norm) else {
        return Err(UpdateError::RollbackUnavailable(
            "running AppImage path has no file name".into(),
        ));
    };
    let backup_name = backup
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !backup_name.starts_with(&prefix) {
        return Err(UpdateError::RollbackUnavailable(
            "backup file does not belong to this AppImage".into(),
        ));
    }
    let bytes = fs::read(&backup).map_err(|err| {
        UpdateError::RollbackUnavailable(format!("cannot read backup {}: {err}", backup.display()))
    })?;
    if bytes.len() < 4 || &bytes[..4] != b"\x7fELF" {
        return Err(UpdateError::RollbackUnavailable(
            "backup file is not a valid AppImage/ELF binary".into(),
        ));
    }
    let parent = target_norm.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(
        ".{}.rollback-{}.part",
        target_norm
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "lxhub".into()),
        std::process::id()
    ));
    let result = (|| -> Result<(), UpdateError> {
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp)
                .map_err(|err| {
                    UpdateError::InstallFailed(format!(
                        "cannot create rollback file {}: {err}",
                        tmp.display()
                    ))
                })?;
            file.write_all(&bytes).map_err(|err| {
                UpdateError::InstallFailed(format!("cannot write rollback: {err}"))
            })?;
            file.sync_all().map_err(|err| {
                UpdateError::InstallFailed(format!("cannot flush rollback: {err}"))
            })?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755));
        }
        fs::rename(&tmp, &target_norm).map_err(|err| {
            UpdateError::InstallFailed(format!(
                "cannot restore {} from backup: {err}",
                target_norm.display()
            ))
        })?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        return result.map(|()| (backup, version));
    }
    let _ = fs::remove_file(&backup);
    log_update(&format!(
        "rolled back AppImage {} from backup {} (version {})",
        target_norm.display(),
        backup.display(),
        version
    ));
    Ok((backup, version))
}

// ---------------------------------------------------------------------------
// Minisign verification and update cache
// ---------------------------------------------------------------------------

fn base64_decode_compact(value: &str) -> Result<Vec<u8>, UpdateError> {
    let compact: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .map_err(|err| UpdateError::SignatureInvalid(format!("invalid base64 signature: {err}")))
}

fn trusted_comment_version(signature: &Signature) -> Option<String> {
    for line in signature.trusted_comment().lines() {
        for token in line.split('\t') {
            if let Some(version) = token.trim().strip_prefix("version:") {
                return Some(version.trim().to_string());
            }
        }
    }
    None
}

/// Verifies a Tauri updater minisign signature (base64 `.sig` contents) for
/// `data` using the base64-encoded public key. When the signature carries a
/// signed version, it must match `expected_version`.
pub fn verify_minisign_signature(
    data: &[u8],
    signature_b64: &str,
    pubkey_b64: &str,
    expected_version: &str,
) -> Result<(), UpdateError> {
    let key_text = String::from_utf8(base64_decode_compact(pubkey_b64)?)
        .map_err(|_| UpdateError::SignatureInvalid("public key is not valid UTF-8".into()))?;
    let public_key = PublicKey::decode(&key_text).map_err(|err| {
        UpdateError::SignatureInvalid(format!("invalid updater public key: {err}"))
    })?;
    let signature_text = String::from_utf8(base64_decode_compact(signature_b64)?)
        .map_err(|_| UpdateError::SignatureInvalid("signature is not valid UTF-8".into()))?;
    let signature = Signature::decode(&signature_text).map_err(|err| {
        UpdateError::SignatureInvalid(format!("invalid minisign signature: {err}"))
    })?;
    public_key.verify(data, &signature, true).map_err(|err| {
        UpdateError::SignatureInvalid(format!("minisign signature verification failed: {err}"))
    })?;
    if let Some(signed_version) = trusted_comment_version(&signature) {
        let matches = match (
            parse_tag_version(&signed_version),
            parse_tag_version(expected_version),
        ) {
            (Some(signed), Some(expected)) => signed == expected,
            _ => signed_version.eq_ignore_ascii_case(expected_version),
        };
        if !matches {
            return Err(UpdateError::SignatureInvalid(format!(
                "update was signed for version {signed_version}, not {expected_version}"
            )));
        }
    }
    Ok(())
}

fn cache_root() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("LXHUB_UPDATE_CACHE_DIR")
        && !dir.trim().is_empty()
    {
        return Some(PathBuf::from(dir));
    }
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(PathBuf::from(xdg).join("lx-hub").join(UPDATES_DIR_NAME));
    }
    let home = std::env::var("HOME").ok()?;
    Some(
        PathBuf::from(home)
            .join(".cache")
            .join("lx-hub")
            .join(UPDATES_DIR_NAME),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedUpdateMeta {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    release_url: Option<String>,
    #[serde(default)]
    release_name: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    asset_name: String,
    #[serde(default)]
    latest_json_url: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    signature: Option<String>,
}

fn safe_asset_name(name: &str) -> String {
    Path::new(name)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty() && n != "." && n != "..")
        .unwrap_or_else(|| "LX-Hub-Next.AppImage".into())
}

fn cache_version_dir(root: &Path, version: &str) -> PathBuf {
    root.join(version)
}

fn cache_package_path(root: &Path, meta: &CachedUpdateMeta) -> PathBuf {
    cache_version_dir(root, &meta.version).join(safe_asset_name(&meta.asset_name))
}

fn write_cache_entry(
    root: &Path,
    meta: &CachedUpdateMeta,
    bytes: &[u8],
) -> Result<PathBuf, UpdateError> {
    let dir = cache_version_dir(root, &meta.version);
    fs::create_dir_all(&dir).map_err(|err| {
        UpdateError::InstallFailed(format!(
            "cannot create update cache {}: {err}",
            dir.display()
        ))
    })?;
    let package = cache_package_path(root, meta);
    let pkg_tmp = dir.join(format!(
        ".{}.{}.part",
        safe_asset_name(&meta.asset_name),
        std::process::id()
    ));
    let meta_path = dir.join("meta.json");
    let meta_tmp = dir.join(format!("meta.json.{}.part", std::process::id()));
    let result = (|| -> Result<(), UpdateError> {
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&pkg_tmp)
                .map_err(|err| UpdateError::InstallFailed(format!("cannot cache update: {err}")))?;
            file.write_all(bytes)
                .map_err(|err| UpdateError::InstallFailed(format!("cannot cache update: {err}")))?;
            file.sync_all()
                .map_err(|err| UpdateError::InstallFailed(format!("cannot flush cache: {err}")))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&pkg_tmp, fs::Permissions::from_mode(0o755));
        }
        fs::rename(&pkg_tmp, &package).map_err(|err| {
            UpdateError::InstallFailed(format!("cannot finalize cached update: {err}"))
        })?;
        let meta_json = serde_json::to_vec_pretty(meta).map_err(|err| {
            UpdateError::InstallFailed(format!("cannot encode cache meta: {err}"))
        })?;
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&meta_tmp)
                .map_err(|err| UpdateError::InstallFailed(format!("cannot cache meta: {err}")))?;
            file.write_all(&meta_json)
                .and_then(|()| file.write_all(b"\n"))
                .and_then(|()| file.sync_all())
                .map_err(|err| UpdateError::InstallFailed(format!("cannot cache meta: {err}")))?;
        }
        fs::rename(&meta_tmp, &meta_path).map_err(|err| {
            UpdateError::InstallFailed(format!("cannot finalize cache meta: {err}"))
        })?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&pkg_tmp);
        let _ = fs::remove_file(&meta_tmp);
    }
    result.map(|()| package)
}

fn cached_version_for_root(root: &Path, version: &str) -> Option<(CachedUpdateMeta, PathBuf)> {
    let dir = cache_version_dir(root, version);
    let meta_text = fs::read_to_string(dir.join("meta.json")).ok()?;
    let meta: CachedUpdateMeta = serde_json::from_str(&meta_text).ok()?;
    if meta.version != version {
        return None;
    }
    let package = cache_package_path(root, &meta);
    let metadata = fs::metadata(&package).ok()?;
    if !metadata.is_file() || metadata.len() < 4 {
        return None;
    }
    Some((meta, package))
}

fn read_cached_update_at(root: &Path, current: &str) -> Option<(CachedUpdateMeta, PathBuf)> {
    let current_version = semver::Version::parse(current).ok()?;
    let entries = fs::read_dir(root).ok()?;
    let mut best: Option<(semver::Version, CachedUpdateMeta, PathBuf)> = None;
    for entry in entries.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(version) = parse_tag_version(&name) else {
            continue;
        };
        if version <= current_version {
            continue;
        }
        let Some((meta, path)) = cached_version_for_root(root, &name) else {
            continue;
        };
        let replace = best
            .as_ref()
            .map(|(current_best, _, _)| version > *current_best)
            .unwrap_or(true);
        if replace {
            best = Some((version, meta, path));
        }
    }
    best.map(|(_, meta, path)| (meta, path))
}

fn remove_cache_version(root: &Path, version: &str) {
    let dir = cache_version_dir(root, version);
    if dir.starts_with(root) {
        let _ = fs::remove_dir_all(dir);
    }
}

fn apply_cached_status(status: &mut UpdateStatus, meta: &CachedUpdateMeta, size: u64) {
    status.phase = "downloaded".into();
    status.latest_version = Some(meta.version.clone());
    status.release_notes = meta.notes.clone().or_else(|| status.release_notes.clone());
    status.release_url = meta
        .release_url
        .clone()
        .or_else(|| status.release_url.clone());
    status.release_name = meta
        .release_name
        .clone()
        .or_else(|| status.release_name.clone());
    status.published_at = meta
        .published_at
        .clone()
        .or_else(|| status.published_at.clone());
    status.asset_name = Some(meta.asset_name.clone());
    status.can_install = true;
    status.error_code = None;
    status.error_detail = None;
    status.progress = UpdateProgress::new(size, Some(size));
}

// ---------------------------------------------------------------------------
// Headless verified AppImage installer (release metadata + SHA-256 + minisign)
// ---------------------------------------------------------------------------

/// File-format magic checked before trusting a downloaded update artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetMagic {
    Elf,
    Zstd,
    Ar,
    Rpm,
}

impl AssetMagic {
    fn for_method(method: &InstallMethod) -> Self {
        match method {
            InstallMethod::Arch => Self::Zstd,
            InstallMethod::Deb => Self::Ar,
            InstallMethod::Rpm => Self::Rpm,
            _ => Self::Elf,
        }
    }

    fn matches(self, chunk: &[u8]) -> bool {
        match self {
            Self::Elf => chunk.len() >= 4 && chunk[..4] == *b"\x7fELF",
            Self::Zstd => chunk.len() >= 4 && chunk[..4] == [0x28, 0xb5, 0x2f, 0xfd],
            Self::Ar => chunk.len() >= 8 && chunk[..8] == *b"!<arch>\n",
            Self::Rpm => chunk.len() >= 4 && chunk[..4] == [0xed, 0xab, 0xee, 0xdb],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Elf => "ELF/AppImage binary",
            Self::Zstd => "Arch package (.pkg.tar.zst)",
            Self::Ar => "Debian package (.deb)",
            Self::Rpm => "RPM package (.rpm)",
        }
    }
}

async fn download_asset_to_temp(
    client: &reqwest::Client,
    asset: &SelectedAsset,
    staging_dir: &Path,
) -> Result<PathBuf, UpdateError> {
    download_asset_with_magic(client, asset, staging_dir, AssetMagic::Elf, |_, _| {}).await
}

async fn download_package_to_temp(
    client: &reqwest::Client,
    asset: &SelectedAsset,
    staging_dir: &Path,
    method: &InstallMethod,
) -> Result<PathBuf, UpdateError> {
    download_asset_with_magic(
        client,
        asset,
        staging_dir,
        AssetMagic::for_method(method),
        |_, _| {},
    )
    .await
}

async fn download_asset_with_magic(
    client: &reqwest::Client,
    asset: &SelectedAsset,
    staging_dir: &Path,
    magic: AssetMagic,
    mut on_progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf, UpdateError> {
    let expected_sha = asset.sha256.as_deref().ok_or_else(|| {
        UpdateError::InstallFailed(format!(
            "no SHA-256 checksum is published for {}",
            asset.name
        ))
    })?;
    if !valid_sha256(expected_sha) {
        return Err(UpdateError::InstallFailed(
            "published SHA-256 checksum is malformed".into(),
        ));
    }
    if asset.url.trim().is_empty() {
        return Err(UpdateError::DownloadFailed(
            "update asset has no download URL".into(),
        ));
    }
    // Stage the download beside the target AppImage so the final replace is
    // an atomic same-filesystem rename (never EXDEV across /tmp and $HOME).
    if !staging_dir.is_dir() {
        return Err(UpdateError::InstallFailed(format!(
            "staging directory {} does not exist",
            staging_dir.display()
        )));
    }
    let target = staging_dir.join(format!("lxhub-download-{}", safe_asset_name(&asset.name)));
    let temp = temp_download_path(&target);
    let result: Result<(), UpdateError> = async {
        let mut response = client
            .get(&asset.url)
            .header(reqwest::header::ACCEPT, "application/octet-stream")
            .send()
            .await
            .map_err(|err| {
                let err = classify_reqwest(&err);
                UpdateError::DownloadFailed(err.detail().to_string())
            })?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let headers = response.headers().clone();
            let body = response.text().await.unwrap_or_default();
            let err = classify_http(status, &headers, &body);
            return Err(UpdateError::DownloadFailed(format!(
                "asset download failed (HTTP {status}): {}",
                err.detail()
            )));
        }
        if let Some(len) = response.content_length()
            && len > MAX_ASSET_BYTES
        {
            return Err(UpdateError::DownloadFailed(format!(
                "update asset is unexpectedly large ({len} bytes)"
            )));
        }
        if let Some(expected_size) = asset.size
            && let Some(len) = response.content_length()
            && len != expected_size
        {
            return Err(UpdateError::DownloadFailed(format!(
                "asset size mismatch: expected {expected_size}, server reports {len}"
            )));
        }
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|err| {
                UpdateError::InstallFailed(format!(
                    "cannot create temporary download file {}: {err}",
                    temp.display()
                ))
            })?;
        let mut hasher = Sha256::new();
        let mut written: u64 = 0;
        let mut first_chunk = true;
        let total_size = asset.size.or_else(|| response.content_length());
        loop {
            let chunk = response.chunk().await.map_err(|err| {
                let mut message = err.to_string();
                let mut source = std::error::Error::source(&err);
                while let Some(cause) = source {
                    message.push_str(": ");
                    message.push_str(&cause.to_string());
                    source = cause.source();
                }
                let classified =
                    classify_reqwest_message(&message, err.is_timeout(), err.is_connect());
                UpdateError::DownloadFailed(classified.detail().to_string())
            })?;
            let Some(chunk) = chunk else { break };
            if chunk.is_empty() {
                continue;
            }
            if first_chunk {
                first_chunk = false;
                if !magic.matches(&chunk) {
                    return Err(UpdateError::DownloadFailed(format!(
                        "downloaded file is not a valid {}",
                        magic.label()
                    )));
                }
            }
            written += chunk.len() as u64;
            if written > MAX_ASSET_BYTES {
                return Err(UpdateError::DownloadFailed(format!(
                    "download exceeded {MAX_ASSET_BYTES} bytes"
                )));
            }
            hasher.update(&chunk);
            file.write_all(&chunk).map_err(|err| {
                UpdateError::InstallFailed(format!("cannot write update file: {err}"))
            })?;
            on_progress(written, total_size);
        }
        file.sync_all().map_err(|err| {
            UpdateError::InstallFailed(format!("cannot flush update file: {err}"))
        })?;
        drop(file);
        if written == 0 {
            return Err(UpdateError::DownloadFailed(
                "downloaded update file is empty".into(),
            ));
        }
        if let Some(expected_size) = asset.size
            && written != expected_size
        {
            return Err(UpdateError::DownloadFailed(format!(
                "downloaded size mismatch: expected {expected_size}, got {written}"
            )));
        }
        let actual = hasher.finalize();
        let actual_hex = actual
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if actual_hex != expected_sha.to_ascii_lowercase() {
            return Err(UpdateError::DownloadFailed(format!(
                "SHA-256 mismatch for {} (expected {expected_sha}, got {actual_hex})",
                asset.name
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp, fs::Permissions::from_mode(0o755)).map_err(|err| {
                UpdateError::InstallFailed(format!("cannot mark update executable: {err}"))
            })?;
        }
        Ok(())
    }
    .await;
    match result {
        Ok(()) => Ok(temp),
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

async fn fetch_latest_json(client: &reqwest::Client, url: &str) -> Result<LatestJson, UpdateError> {
    let (_, _, body) = fetch_bytes(client, url, 512 * 1024).await.map_err(|err| {
        if matches!(err, UpdateError::NoCompatiblePackage(_)) {
            UpdateError::NoUpdaterManifest(err.detail().to_string())
        } else {
            err
        }
    })?;
    let text = String::from_utf8(body)
        .map_err(|_| UpdateError::InvalidResponse("latest.json is not valid UTF-8".into()))?;
    serde_json::from_str(&text).map_err(|err| {
        UpdateError::InvalidResponse(format!("invalid latest.json updater manifest: {err}"))
    })
}

/// Builds the elevated package-manager invocation used to install a verified
/// native release package (Arch `.pkg.tar.zst`, Debian `.deb`, RPM `.rpm`).
fn package_install_invocation(
    method: &InstallMethod,
    path: &Path,
) -> Result<(String, Vec<String>), UpdateError> {
    if !method.is_native_package() {
        return Err(UpdateError::InstallFailed(format!(
            "automatic package installation is not available for '{}' installations",
            method.label()
        )));
    }
    let pkg = path.to_string_lossy().to_string();
    let args = match method {
        InstallMethod::Arch => vec![
            "pacman".to_string(),
            "-U".to_string(),
            "--noconfirm".to_string(),
            pkg,
        ],
        InstallMethod::Deb => vec![
            "apt-get".to_string(),
            "install".to_string(),
            "-y".to_string(),
            pkg,
        ],
        InstallMethod::Rpm => vec![
            "dnf".to_string(),
            "install".to_string(),
            "-y".to_string(),
            pkg,
        ],
        _ => unreachable!("checked is_native_package above"),
    };
    Ok(("pkexec".to_string(), args))
}

fn run_package_installer(program: &str, args: &[String]) -> Result<(), UpdateError> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| {
            UpdateError::InstallFailed(format!(
                "cannot start {program}: {err} (install the downloaded package manually)"
            ))
        })?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let raw = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    let lines: Vec<&str> = raw.lines().filter(|line| !line.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(4)..].join(" | ");
    let detail = sanitize_detail(&tail);
    let hint = match output.status.code() {
        Some(126) | Some(127) => {
            " (authorization cancelled or pkexec/package manager unavailable; install the downloaded package manually)"
        }
        _ => "",
    };
    Err(UpdateError::InstallFailed(format!(
        "{program} exited with {}{hint}: {}",
        output.status,
        if detail.is_empty() {
            "no output"
        } else {
            &detail
        }
    )))
}

async fn install_native_package_headless(
    client: &reqwest::Client,
    current: &str,
    prefs: &UpdatePreferences,
    method: &InstallMethod,
    api_base: &str,
) -> UpdateStatus {
    let result: Result<UpdateStatus, UpdateError> = async {
        let current_version = semver::Version::parse(current).map_err(|err| {
            UpdateError::InvalidResponse(format!(
                "installed version '{current}' is not valid SemVer: {err}"
            ))
        })?;
        let releases = fetch_releases(client, lxhub_core::REPO_URL, api_base).await?;
        let selected = select_release(&current_version, releases, prefs.channel)?;
        if selected.version.cmp(&current_version) != Ordering::Greater {
            let mut view = empty_view("up_to_date", current, method, prefs);
            view.latest_version = Some(selected.version.to_string());
            view.release_url = (!selected.release.html_url.trim().is_empty())
                .then(|| selected.release.html_url.clone());
            return Ok(view);
        }
        let latest = selected.version.to_string();
        let release = selected.release;
        let manifest = fetch_manifest(client, &release).await?;
        if let Some(manifest) = manifest.as_ref()
            && manifest.version != latest
        {
            return Err(UpdateError::InvalidResponse(format!(
                "update manifest version {} does not match release {latest}",
                manifest.version
            )));
        }
        let asset =
            resolve_asset(client, method, current_arch(), &release, manifest.as_ref()).await?;
        let root = cache_root().ok_or_else(|| {
            UpdateError::InstallFailed("cannot locate the update cache directory".into())
        })?;
        fs::create_dir_all(&root).map_err(|err| {
            UpdateError::InstallFailed(format!("cannot create update cache: {err}"))
        })?;
        let temp = download_package_to_temp(client, &asset, &root, method).await?;
        let pkg_path = root.join(safe_asset_name(&asset.name));
        let prepare = fs::rename(&temp, &pkg_path).map_err(|err| {
            let _ = fs::remove_file(&temp);
            UpdateError::InstallFailed(format!(
                "cannot stage verified package at {}: {err}",
                pkg_path.display()
            ))
        });
        if let Err(error) = prepare {
            return Err(error);
        }
        let invocation = package_install_invocation(method, &pkg_path);
        let (program, args) = match invocation {
            Ok(pair) => pair,
            Err(error) => {
                let _ = fs::remove_file(&pkg_path);
                return Err(error);
            }
        };
        let installed = run_package_installer(&program, &args);
        let _ = fs::remove_file(&pkg_path);
        installed?;
        let mut view = empty_view("installed_restart_required", current, method, prefs);
        view.latest_version = Some(latest.clone());
        view.release_url = (!release.html_url.trim().is_empty()).then(|| release.html_url.clone());
        view.release_name = release
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        view.release_notes = truncate_notes(release.body.as_deref().unwrap_or(""))
            .or_else(|| manifest.as_ref().and_then(|m| m.notes.clone()));
        view.published_at = release.published_at.clone();
        view.asset_name = Some(asset.name.clone());
        view.can_restart = true;
        view.progress = UpdateProgress::new(asset.size.unwrap_or(0), asset.size);
        refresh_rollback_fields(&mut view, method);
        log_update(&format!(
            "installed native package update {} -> {} ({}, sha256 {})",
            method.label(),
            latest,
            asset.name,
            asset.sha256.as_deref().unwrap_or("-")
        ));
        Ok(view)
    }
    .await;

    match result {
        Ok(view) => view,
        Err(error) => {
            log_update(&format!(
                "install failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            failed_view(current, method, prefs, &error)
        }
    }
}

async fn install_update_with(
    client: &reqwest::Client,
    current: &str,
    prefs: &UpdatePreferences,
    method: &InstallMethod,
    api_base: &str,
    pubkey_b64: &str,
) -> UpdateStatus {
    if method.is_native_package() {
        return install_native_package_headless(client, current, prefs, method, api_base).await;
    }
    let current_version = match semver::Version::parse(current) {
        Ok(version) => version,
        Err(err) => {
            let error = UpdateError::InvalidResponse(format!(
                "installed version '{current}' is not valid SemVer: {err}"
            ));
            return failed_view(current, method, prefs, &error);
        }
    };
    let InstallMethod::AppImage(target) = method else {
        let mut view = empty_view("available", current, method, prefs);
        // Package managers own installation; never self-install deb/rpm/AUR/source.
        let error = UpdateError::InstallFailed(format!(
            "automatic installation is not available for '{}' installations; use the package manager or release page",
            method.label()
        ));
        view.phase = "failed".into();
        view.error_code = Some(error.code().into());
        view.error_detail = Some(error.detail().into());
        view.can_install = false;
        log_update(&format!(
            "install failed [{}]: {}",
            error.log_label(),
            error.detail()
        ));
        return view;
    };

    let result: Result<UpdateStatus, UpdateError> = async {
        let releases = fetch_releases(client, lxhub_core::REPO_URL, api_base).await?;
        let selected = select_release(&current_version, releases, prefs.channel)?;
        if selected.version.cmp(&current_version) != Ordering::Greater {
            let mut view = empty_view("up_to_date", current, method, prefs);
            view.latest_version = Some(selected.version.to_string());
            view.release_url = (!selected.release.html_url.trim().is_empty())
                .then(|| selected.release.html_url.clone());
            return Ok(view);
        }
        let latest = selected.version.to_string();
        let release = selected.release;
        let manifest = fetch_manifest(client, &release).await?;
        if let Some(manifest) = manifest.as_ref()
            && manifest.version != latest
        {
            return Err(UpdateError::InvalidResponse(format!(
                "update manifest version {} does not match release {latest}",
                manifest.version
            )));
        }
        let asset =
            resolve_asset(client, method, current_arch(), &release, manifest.as_ref()).await?;
        let latest_json_url = release
            .assets
            .iter()
            .find(|entry| entry.name == LATEST_JSON_NAME && !entry.download_url().trim().is_empty())
            .map(|entry| entry.download_url().to_string())
            .ok_or_else(|| {
                UpdateError::NoUpdaterManifest(format!(
                    "release {} does not publish {LATEST_JSON_NAME}",
                    release.tag_name
                ))
            })?;
        let latest_json = fetch_latest_json(client, &latest_json_url).await?;
        let announced = parse_tag_version(&latest_json.version).ok_or_else(|| {
            UpdateError::InvalidResponse(format!(
                "latest.json has an invalid version '{}'",
                latest_json.version
            ))
        })?;
        if announced != selected.version {
            return Err(UpdateError::InvalidResponse(format!(
                "latest.json version {} does not match release {latest}",
                latest_json.version
            )));
        }
        let platform = latest_json.platforms.get(PLUGIN_TARGET).ok_or_else(|| {
            UpdateError::NoUpdaterManifest(format!("latest.json has no entry for {PLUGIN_TARGET}"))
        })?;
        if platform.signature.trim().is_empty() || platform.url.trim().is_empty() {
            return Err(UpdateError::NoUpdaterManifest(
                "latest.json platform entry is missing signature or url".into(),
            ));
        }
        if platform.url.trim() != asset.url.trim() {
            return Err(UpdateError::InvalidResponse(
                "latest.json download URL does not match the release asset URL".into(),
            ));
        }
        let target = normalized_appimage_path(target);
        let staging_dir = target
            .parent()
            .filter(|parent| parent.is_dir())
            .ok_or_else(|| {
                UpdateError::InstallFailed(format!(
                    "target directory for {} is not writable or missing",
                    target.display()
                ))
            })?;
        let temp = download_asset_to_temp(client, &asset, staging_dir).await?;
        let cleanup_temp = |path: &Path| {
            let _ = fs::remove_file(path);
        };
        let bytes = match fs::read(&temp) {
            Ok(bytes) => bytes,
            Err(err) => {
                cleanup_temp(&temp);
                return Err(UpdateError::DownloadFailed(format!(
                    "cannot read downloaded update: {err}"
                )));
            }
        };
        if let Err(error) =
            verify_minisign_signature(&bytes, &platform.signature, pubkey_b64, &latest)
        {
            cleanup_temp(&temp);
            return Err(error);
        }
        if let Err(error) = create_appimage_backup(&target, current) {
            cleanup_temp(&temp);
            return Err(error);
        }
        if let Err(err) = fs::rename(&temp, &target) {
            cleanup_temp(&temp);
            return Err(UpdateError::InstallFailed(format!(
                "cannot replace {} atomically: {err}",
                target.display()
            )));
        }
        let mut view = empty_view("installed_restart_required", current, method, prefs);
        view.latest_version = Some(latest.clone());
        view.release_url = (!release.html_url.trim().is_empty())
            .then(|| release.html_url.clone())
            .or(latest_json.platforms.get(PLUGIN_TARGET).and(None));
        view.release_name = release
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        view.release_notes =
            truncate_notes(release.body.as_deref().unwrap_or("")).or(latest_json.notes);
        view.published_at = latest_json
            .pub_date
            .or_else(|| release.published_at.clone());
        view.asset_name = Some(asset.name.clone());
        view.can_restart = true;
        view.progress = UpdateProgress::new(
            bytes.len() as u64,
            Some(asset.size.unwrap_or(bytes.len() as u64)),
        );
        refresh_rollback_fields(&mut view, method);
        log_update(&format!(
            "installed AppImage update {} -> {} (sha256 {})",
            target.display(),
            latest,
            asset.sha256.as_deref().unwrap_or("-")
        ));
        Ok(view)
    }
    .await;

    match result {
        Ok(view) => view,
        Err(error) => {
            log_update(&format!(
                "install failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            failed_view(current, method, prefs, &error)
        }
    }
}

async fn install_update_headless_with(prefs: &UpdatePreferences, pubkey_b64: &str) -> UpdateStatus {
    let current = env!("CARGO_PKG_VERSION");
    let method = detect_install_method();
    let client = match build_client(current, DOWNLOAD_TIMEOUT) {
        Ok(client) => client,
        Err(error) => return failed_view(current, &method, prefs, &error),
    };
    install_update_with(&client, current, prefs, &method, &api_base(), pubkey_b64).await
}

// ---------------------------------------------------------------------------
// Rollback entry points
// ---------------------------------------------------------------------------

fn rollback_for_method(
    current: &str,
    prefs: &UpdatePreferences,
    method: &InstallMethod,
) -> UpdateStatus {
    let InstallMethod::AppImage(target) = method else {
        let error = UpdateError::RollbackUnavailable(format!(
            "rollback for '{}' installations is handled by the package manager (reinstall the previous package version)",
            method.label()
        ));
        log_update(&format!(
            "rollback unavailable [{}]: {}",
            error.log_label(),
            error.detail()
        ));
        return failed_view(current, method, prefs, &error);
    };
    match rollback_appimage(target) {
        Ok((_, version)) => {
            let mut status = empty_view("installed_restart_required", current, method, prefs);
            status.latest_version = Some(version);
            status.can_restart = true;
            status.progress = UpdateProgress::new(0, None);
            refresh_rollback_fields(&mut status, method);
            status
        }
        Err(error) => {
            log_update(&format!(
                "rollback failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            failed_view(current, method, prefs, &error)
        }
    }
}

/// Headless rollback used by `--update-rollback`.
pub fn rollback_update_headless() -> UpdateStatus {
    let current = env!("CARGO_PKG_VERSION");
    let prefs = load_preferences_or_default();
    let method = detect_install_method();
    rollback_for_method(current, &prefs, &method)
}

// ---------------------------------------------------------------------------
// Tauri updater plugin helpers and manager
// ---------------------------------------------------------------------------

fn map_plugin_error(err: tauri_plugin_updater::Error) -> UpdateError {
    use tauri_plugin_updater::Error as P;
    let message = sanitize_detail(&err.to_string());
    match err {
        P::Minisign(_) | P::Base64(_) | P::SignatureUtf8(_) | P::SignedVersionMismatch { .. } => {
            UpdateError::SignatureInvalid(message)
        }
        P::Network(_) | P::Reqwest(_) => UpdateError::DownloadFailed(message),
        P::InsecureTransportProtocol
        | P::ReleaseNotFound
        | P::TargetNotFound(_)
        | P::TargetsNotFound(_)
        | P::Serialization(_) => UpdateError::InvalidResponse(message),
        _ => UpdateError::InstallFailed(message),
    }
}

fn plugin_updater(
    app: &AppHandle,
    latest_json_url: &str,
    appimage_target: Option<&Path>,
) -> Result<tauri_plugin_updater::Updater, UpdateError> {
    let endpoint = tauri::Url::parse(latest_json_url.trim()).map_err(|err| {
        UpdateError::InvalidResponse(format!("invalid updater endpoint URL: {err}"))
    })?;
    let mut builder = app
        .updater_builder()
        .pubkey(UPDATER_PUBKEY)
        .endpoints(vec![endpoint])
        .map_err(map_plugin_error)?
        .timeout(DOWNLOAD_TIMEOUT);
    if let Some(target) = appimage_target {
        builder = builder.executable_path(target);
    }
    builder.build().map_err(map_plugin_error)
}

async fn plugin_check_update(
    app: &AppHandle,
    latest_json_url: &str,
    appimage_target: &Path,
    expected_version: &str,
) -> Result<tauri_plugin_updater::Update, UpdateError> {
    let updater = plugin_updater(app, latest_json_url, Some(appimage_target))?;
    let update = updater.check().await.map_err(map_plugin_error)?;
    let Some(update) = update else {
        return Err(UpdateError::NoCompatiblePackage(format!(
            "updater endpoint did not announce a newer version than {expected_version}"
        )));
    };
    let announced = parse_tag_version(&update.version).ok_or_else(|| {
        UpdateError::InvalidResponse(format!(
            "updater announced an invalid version '{}'",
            update.version
        ))
    })?;
    let expected = parse_tag_version(expected_version).ok_or_else(|| {
        UpdateError::InvalidResponse("expected update version is not valid SemVer".into())
    })?;
    if announced != expected {
        return Err(UpdateError::InvalidResponse(format!(
            "updater announced version {}, expected {expected_version}",
            update.version
        )));
    }
    Ok(update)
}

fn emit_update_status(app: Option<&AppHandle>, status: &UpdateStatus) {
    if let Some(app) = app {
        let _ = app.emit(UPDATE_EVENT, status);
    }
}

struct BusyGuard<'a>(&'a AtomicBool);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, AtomicOrdering::SeqCst);
    }
}

/// Shared in-app update state, background loop and Tauri commands backing store.
pub struct UpdateManager {
    status: Mutex<UpdateStatus>,
    selected: Mutex<Option<SelectedInstall>>,
    app: Mutex<Option<AppHandle>>,
    cancel: AtomicBool,
    busy: AtomicBool,
    notified_version: Mutex<Option<String>>,
}

impl Default for UpdateManager {
    fn default() -> Self {
        Self::new()
    }
}

impl UpdateManager {
    pub fn new() -> Self {
        let prefs = load_preferences_or_default();
        let current = env!("CARGO_PKG_VERSION").to_string();
        let method = detect_install_method();
        let mut status = empty_view("idle", &current, &method, &prefs);
        if method.can_self_install()
            && let Some(root) = cache_root()
            && let Some((meta, path)) = read_cached_update_at(&root, &current)
            && let Ok(meta_info) = fs::metadata(&path)
        {
            apply_cached_status(&mut status, &meta, meta_info.len());
        }
        refresh_rollback_fields(&mut status, &method);
        Self {
            status: Mutex::new(status),
            selected: Mutex::new(None),
            app: Mutex::new(None),
            cancel: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            notified_version: Mutex::new(None),
        }
    }

    pub fn set_app(&self, app: AppHandle) {
        if let Ok(mut slot) = self.app.lock() {
            *slot = Some(app);
        }
    }

    fn app_handle(&self) -> Option<AppHandle> {
        self.app.lock().ok().and_then(|slot| slot.clone())
    }

    pub fn snapshot(&self) -> UpdateStatus {
        self.status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_else(|_| {
                empty_view(
                    "failed",
                    env!("CARGO_PKG_VERSION"),
                    &InstallMethod::Unknown,
                    &UpdatePreferences::default(),
                )
            })
    }

    fn preferences(&self) -> UpdatePreferences {
        self.snapshot().prefs
    }

    fn emit_status(&self, status: &UpdateStatus) {
        let app = self.app_handle();
        emit_update_status(app.as_ref(), status);
    }

    fn update_status<F: FnOnce(&mut UpdateStatus)>(&self, f: F) -> UpdateStatus {
        let updated = {
            let mut guard = match self.status.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            f(&mut guard);
            guard.clone()
        };
        self.emit_status(&updated);
        updated
    }

    fn set_status(&self, status: UpdateStatus, selected: Option<SelectedInstall>) {
        if let Ok(mut slot) = self.selected.lock() {
            *slot = selected;
        }
        if let Ok(mut guard) = self.status.lock() {
            *guard = status.clone();
        }
        self.emit_status(&status);
    }

    fn try_busy(&self) -> Option<BusyGuard<'_>> {
        self.busy
            .compare_exchange(false, true, AtomicOrdering::SeqCst, AtomicOrdering::SeqCst)
            .ok()
            .map(|_| BusyGuard(&self.busy))
    }

    fn report_progress(&self, downloaded: u64, total: Option<u64>) {
        let updated = {
            let mut guard = match self.status.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.phase = "downloading".into();
            guard.progress = UpdateProgress::new(downloaded, total);
            guard.clone()
        };
        self.emit_status(&updated);
    }

    fn maybe_notify(&self, version: Option<&str>, phase: &str) {
        if !matches!(phase, "available" | "downloaded") {
            return;
        }
        let Some(version) = version else { return };
        if self.app_handle().is_none() {
            return;
        }
        let mut slot = match self.notified_version.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        if slot.as_deref() == Some(version) {
            return;
        }
        *slot = Some(version.to_string());
        crate::desktop::spawn_notification(
            "LX-Hub-Next update".into(),
            format!("Version {version} is available."),
        );
    }

    /// Runs an update check. Automatic checks honour `autoCheck`, `autoDownload`
    /// and `autoInstall`; manual checks only refresh the status.
    pub async fn check(self: &Arc<Self>, automatic: bool) -> UpdateStatus {
        let prefs = self.preferences();
        if automatic && !prefs.auto_check {
            return self.snapshot();
        }
        let phase = self.snapshot().phase;
        if matches!(
            phase.as_str(),
            "downloading" | "verifying" | "installing" | "rolling_back"
        ) {
            return self.snapshot();
        }
        self.update_status(|status| {
            status.phase = "checking".into();
            status.error_code = None;
            status.error_detail = None;
            status.can_restart = false;
            status.progress = UpdateProgress::default();
            status.prefs = prefs.clone();
        });
        let current = env!("CARGO_PKG_VERSION");
        let method = detect_install_method();
        let client = match build_client(current, CHECK_TIMEOUT) {
            Ok(client) => client,
            Err(error) => {
                log_update(&format!(
                    "check failed [{}]: {}",
                    error.log_label(),
                    error.detail()
                ));
                let status = failed_view(current, &method, &prefs, &error);
                self.set_status(status.clone(), None);
                return status;
            }
        };
        let outcome = check_detailed(
            &client,
            current,
            lxhub_core::REPO_URL,
            &api_base(),
            &method,
            &prefs,
        )
        .await;
        let mut status = outcome.status;
        if status.phase == "available"
            && let Some(selected) = outcome.selected.as_ref()
            && let Some(root) = cache_root()
            && let Some((meta, path)) = cached_version_for_root(&root, &selected.version)
            && let Ok(info) = fs::metadata(&path)
        {
            apply_cached_status(&mut status, &meta, info.len());
        }
        refresh_rollback_fields(&mut status, &method);
        let phase = status.phase.clone();
        let latest = status.latest_version.clone();
        let can_install = status.can_install;
        self.set_status(status.clone(), outcome.selected);
        self.maybe_notify(latest.as_deref(), &phase);
        if automatic && phase == "available" && can_install {
            if prefs.auto_install {
                return self.install_update().await;
            }
            if prefs.auto_download {
                return self.download_update().await;
            }
        }
        status
    }

    pub fn start_background(self: &Arc<Self>, app: AppHandle) {
        self.set_app(app);
        let manager = self.clone();
        let _ = std::thread::Builder::new()
            .name("lxhub-update-check".into())
            .spawn(move || {
                std::thread::sleep(AUTO_CHECK_DELAY);
                loop {
                    let prefs = manager.preferences();
                    if prefs.auto_check {
                        let check_manager = manager.clone();
                        let _ = tauri::async_runtime::block_on(check_manager.check(true));
                    }
                    std::thread::sleep(AUTO_CHECK_INTERVAL);
                }
            });
    }

    pub fn set_preferences(
        self: &Arc<Self>,
        prefs: UpdatePreferences,
    ) -> Result<UpdateStatus, String> {
        save_preferences(&prefs)?;
        let status = self.update_status(|status| {
            status.prefs = prefs.clone();
        });
        Ok(status)
    }

    pub fn cancel_download(&self) -> UpdateStatus {
        self.cancel.store(true, AtomicOrdering::SeqCst);
        self.snapshot()
    }

    async fn plugin_download_and_store(
        self: &Arc<Self>,
        app: &AppHandle,
        method: &InstallMethod,
        selected: &SelectedInstall,
        latest_json_url: &str,
    ) -> Result<PathBuf, UpdateError> {
        let InstallMethod::AppImage(target) = method else {
            return Err(UpdateError::InstallFailed(
                "only AppImage installations can self-update".into(),
            ));
        };
        let update = plugin_check_update(app, latest_json_url, target, &selected.version).await?;
        let signature = update.signature.clone();
        self.cancel.store(false, AtomicOrdering::SeqCst);
        let progress_manager = self.clone();
        let mut downloaded: u64 = 0;
        let mut last_percent: Option<u64> = None;
        let mut last_emit = std::time::Instant::now();
        let cancel_manager = self.clone();
        let mut cancel_future = Box::pin(async move {
            loop {
                if cancel_manager.cancel.load(AtomicOrdering::SeqCst) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        let mut download_future = Box::pin(update.download(
            move |chunk_len, total| {
                downloaded += chunk_len as u64;
                let percent = total
                    .filter(|t| *t > 0)
                    .map(|t| ((downloaded as f64 / t as f64) * 100.0).floor() as u64);
                let emit = match percent {
                    Some(percent) => {
                        last_percent != Some(percent)
                            && (percent > last_percent.unwrap_or(0)
                                || last_emit.elapsed() >= Duration::from_millis(100))
                    }
                    None => last_emit.elapsed() >= Duration::from_millis(100),
                };
                if emit {
                    last_percent = percent;
                    last_emit = std::time::Instant::now();
                    progress_manager.report_progress(downloaded, total);
                }
            },
            || {},
        ));
        let result = tokio::select! {
            result = &mut download_future => result.map_err(map_plugin_error),
            _ = &mut cancel_future => Err(UpdateError::Cancelled),
        };
        drop(download_future);
        let bytes = result?;
        if bytes.len() < 4 || &bytes[..4] != b"\x7fELF" {
            return Err(UpdateError::DownloadFailed(
                "downloaded update is not a valid AppImage/ELF binary".into(),
            ));
        }
        let expected_sha = selected.asset_sha256.as_deref().ok_or_else(|| {
            UpdateError::InstallFailed(format!(
                "no SHA-256 checksum is published for {}",
                selected.asset_name.as_deref().unwrap_or("update asset")
            ))
        })?;
        if !valid_sha256(expected_sha) {
            return Err(UpdateError::InstallFailed(
                "published SHA-256 checksum is malformed".into(),
            ));
        }
        let actual_sha = sha256_hex(&bytes);
        if actual_sha != expected_sha.to_ascii_lowercase() {
            return Err(UpdateError::SignatureInvalid(format!(
                "SHA-256 mismatch for {} (expected {expected_sha}, got {actual_sha})",
                selected.asset_name.as_deref().unwrap_or("update asset")
            )));
        }
        let root = cache_root().ok_or_else(|| {
            UpdateError::InstallFailed("cannot locate the update cache directory".into())
        })?;
        let meta = CachedUpdateMeta {
            version: selected.version.clone(),
            notes: selected.notes.clone(),
            release_url: selected.release_url.clone(),
            release_name: selected.release_name.clone(),
            published_at: selected.published_at.clone(),
            asset_name: selected
                .asset_name
                .clone()
                .unwrap_or_else(|| "LX-Hub-Next_amd64.AppImage".into()),
            latest_json_url: Some(latest_json_url.to_string()),
            sha256: Some(expected_sha.to_ascii_lowercase()),
            signature: Some(signature),
        };
        write_cache_entry(&root, &meta, &bytes)
    }

    /// Downloads a verified native release package (Arch/Deb/Rpm) into the
    /// update cache with progress, emitting a `downloaded` status when ready.
    async fn download_native_package(
        self: &Arc<Self>,
        client: &reqwest::Client,
        method: &InstallMethod,
        selected: &SelectedInstall,
        prefs: &UpdatePreferences,
        current: &str,
    ) -> UpdateStatus {
        let Some(asset) = selected.asset.clone() else {
            let error = UpdateError::InstallFailed(
                "selected release does not include a native package asset".into(),
            );
            let failed = failed_view(current, method, prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        };
        self.update_status(|entry| {
            entry.phase = "downloading".into();
            entry.latest_version = Some(selected.version.clone());
            entry.release_notes = selected.notes.clone();
            entry.release_url = selected.release_url.clone();
            entry.release_name = selected.release_name.clone();
            entry.published_at = selected.published_at.clone();
            entry.asset_name = selected.asset_name.clone();
            entry.can_install = true;
            entry.progress = UpdateProgress::default();
            entry.error_code = None;
            entry.error_detail = None;
        });
        match self
            .fetch_native_package(client, method, selected, &asset)
            .await
        {
            Ok((path, size)) => {
                let mut done = self.snapshot();
                done.phase = "downloaded".into();
                done.can_install = true;
                done.can_restart = false;
                done.error_code = None;
                done.error_detail = None;
                done.progress = UpdateProgress::new(size, Some(size));
                refresh_rollback_fields(&mut done, method);
                self.set_status(done.clone(), Some(selected.clone()));
                log_update(&format!(
                    "downloaded native package update {} -> {} {} ({} bytes)",
                    method.label(),
                    selected.version,
                    path.display(),
                    size
                ));
                done
            }
            Err(error) => {
                log_update(&format!(
                    "download failed [{}]: {}",
                    error.log_label(),
                    error.detail()
                ));
                let mut failed = failed_view(current, method, prefs, &error);
                failed.latest_version = Some(selected.version.clone());
                failed.release_notes = selected.notes.clone();
                failed.release_url = selected.release_url.clone();
                failed.release_name = selected.release_name.clone();
                failed.published_at = selected.published_at.clone();
                failed.asset_name = selected.asset_name.clone();
                failed.can_install = true;
                failed.progress = self.snapshot().progress;
                self.set_status(failed.clone(), Some(selected.clone()));
                failed
            }
        }
    }

    async fn fetch_native_package(
        self: &Arc<Self>,
        client: &reqwest::Client,
        method: &InstallMethod,
        selected: &SelectedInstall,
        asset: &SelectedAsset,
    ) -> Result<(PathBuf, u64), UpdateError> {
        let root = cache_root().ok_or_else(|| {
            UpdateError::InstallFailed("cannot locate the update cache directory".into())
        })?;
        fs::create_dir_all(&root).map_err(|err| {
            UpdateError::InstallFailed(format!("cannot create update cache: {err}"))
        })?;
        let expected_sha = asset
            .sha256
            .as_deref()
            .map(|value| value.to_ascii_lowercase())
            .filter(|value| valid_sha256(value))
            .ok_or_else(|| {
                UpdateError::InstallFailed(format!(
                    "no valid SHA-256 checksum is published for {}",
                    asset.name
                ))
            })?;
        let progress_manager = self.clone();
        let mut last_emit = std::time::Instant::now();
        let mut last_percent: Option<u64> = None;
        let temp = download_asset_with_magic(
            client,
            asset,
            &root,
            AssetMagic::for_method(method),
            move |written, total| {
                let percent = total
                    .filter(|t| *t > 0)
                    .map(|t| ((written as f64 / t as f64) * 100.0).floor() as u64);
                let emit = match percent {
                    Some(percent) => {
                        last_percent != Some(percent)
                            && (percent > last_percent.unwrap_or(0)
                                || last_emit.elapsed() >= Duration::from_millis(100))
                    }
                    None => last_emit.elapsed() >= Duration::from_millis(100),
                };
                if emit {
                    last_percent = percent;
                    last_emit = std::time::Instant::now();
                    progress_manager.report_progress(written, total);
                }
            },
        )
        .await?;
        let bytes = match fs::read(&temp) {
            Ok(bytes) => bytes,
            Err(err) => {
                let _ = fs::remove_file(&temp);
                return Err(UpdateError::DownloadFailed(format!(
                    "cannot read downloaded package: {err}"
                )));
            }
        };
        let _ = fs::remove_file(&temp);
        if bytes.len() < 4 {
            return Err(UpdateError::DownloadFailed(
                "downloaded package is empty".into(),
            ));
        }
        let actual = sha256_hex(&bytes);
        if actual != expected_sha {
            return Err(UpdateError::DownloadFailed(format!(
                "SHA-256 mismatch for {} (expected {expected_sha}, got {actual})",
                asset.name
            )));
        }
        let meta = CachedUpdateMeta {
            version: selected.version.clone(),
            notes: selected.notes.clone(),
            release_url: selected.release_url.clone(),
            release_name: selected.release_name.clone(),
            published_at: selected.published_at.clone(),
            asset_name: asset.name.clone(),
            latest_json_url: None,
            sha256: Some(expected_sha),
            signature: None,
        };
        let path = write_cache_entry(&root, &meta, &bytes)?;
        let size = bytes.len() as u64;
        Ok((path, size))
    }

    /// Verifies and installs a cached/downloaded native package through
    /// `pkexec` and the system package manager, then requests a restart.
    async fn install_native_update(
        self: &Arc<Self>,
        client: &reqwest::Client,
        method: &InstallMethod,
        selected: &SelectedInstall,
        prefs: &UpdatePreferences,
        current: &str,
    ) -> UpdateStatus {
        let Some(asset) = selected.asset.clone() else {
            let error = UpdateError::InstallFailed(
                "selected release does not include a native package asset".into(),
            );
            let failed = failed_view(current, method, prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        };
        let expected_sha = match asset
            .sha256
            .as_deref()
            .map(|value| value.to_ascii_lowercase())
            .filter(|value| valid_sha256(value))
        {
            Some(sha) => sha,
            None => {
                let error = UpdateError::InstallFailed(format!(
                    "no valid SHA-256 checksum is published for {}",
                    asset.name
                ));
                let failed = failed_view(current, method, prefs, &error);
                self.set_status(failed.clone(), None);
                return failed;
            }
        };
        let cached = cache_root().and_then(|root| {
            let (meta, path) = cached_version_for_root(&root, &selected.version)?;
            if meta.version != selected.version || meta.asset_name != asset.name {
                return None;
            }
            let bytes = fs::read(&path).ok()?;
            (bytes.len() >= 4 && sha256_hex(&bytes) == expected_sha).then_some(path)
        });
        let package_path = match cached {
            Some(path) => {
                self.update_status(|entry| {
                    entry.phase = "downloaded".into();
                    entry.latest_version = Some(selected.version.clone());
                    entry.asset_name = selected.asset_name.clone();
                    entry.can_install = true;
                    entry.error_code = None;
                    entry.error_detail = None;
                });
                path
            }
            None => {
                self.update_status(|entry| {
                    entry.phase = "downloading".into();
                    entry.latest_version = Some(selected.version.clone());
                    entry.release_notes = selected.notes.clone();
                    entry.release_url = selected.release_url.clone();
                    entry.release_name = selected.release_name.clone();
                    entry.published_at = selected.published_at.clone();
                    entry.asset_name = selected.asset_name.clone();
                    entry.can_install = true;
                    entry.progress = UpdateProgress::default();
                    entry.error_code = None;
                    entry.error_detail = None;
                });
                match self
                    .fetch_native_package(client, method, selected, &asset)
                    .await
                {
                    Ok((path, _)) => path,
                    Err(error) => {
                        log_update(&format!(
                            "install download failed [{}]: {}",
                            error.log_label(),
                            error.detail()
                        ));
                        let mut failed = failed_view(current, method, prefs, &error);
                        failed.latest_version = Some(selected.version.clone());
                        failed.release_notes = selected.notes.clone();
                        failed.release_url = selected.release_url.clone();
                        failed.release_name = selected.release_name.clone();
                        failed.published_at = selected.published_at.clone();
                        failed.asset_name = selected.asset_name.clone();
                        failed.can_install = true;
                        failed.progress = self.snapshot().progress;
                        self.set_status(failed.clone(), Some(selected.clone()));
                        return failed;
                    }
                }
            }
        };
        let size = fs::metadata(&package_path)
            .map(|meta| meta.len())
            .unwrap_or(0);
        self.update_status(|entry| {
            entry.phase = "verifying".into();
            entry.progress = UpdateProgress::new(size, Some(size));
        });
        self.update_status(|entry| {
            entry.phase = "installing".into();
            entry.progress = UpdateProgress::new(size, Some(size));
        });
        let result = package_install_invocation(method, &package_path)
            .and_then(|(program, args)| run_package_installer(&program, &args));
        if let Some(root) = cache_root() {
            remove_cache_version(&root, &selected.version);
        }
        match result {
            Ok(()) => {
                let mut installed =
                    empty_view("installed_restart_required", current, method, prefs);
                installed.latest_version = Some(selected.version.clone());
                installed.release_url = selected.release_url.clone();
                installed.release_name = selected.release_name.clone();
                installed.release_notes = selected.notes.clone();
                installed.published_at = selected.published_at.clone();
                installed.asset_name = selected.asset_name.clone();
                installed.can_restart = true;
                installed.progress = UpdateProgress::new(size, Some(size));
                refresh_rollback_fields(&mut installed, method);
                self.set_status(installed.clone(), Some(selected.clone()));
                log_update(&format!(
                    "installed native package update {} -> {} ({}, sha256 {})",
                    method.label(),
                    selected.version,
                    asset.name,
                    expected_sha
                ));
                installed
            }
            Err(error) => {
                log_update(&format!(
                    "install failed [{}]: {}",
                    error.log_label(),
                    error.detail()
                ));
                let mut failed = failed_view(current, method, prefs, &error);
                failed.latest_version = Some(selected.version.clone());
                failed.release_url = selected.release_url.clone();
                failed.release_name = selected.release_name.clone();
                failed.release_notes = selected.notes.clone();
                failed.published_at = selected.published_at.clone();
                failed.asset_name = selected.asset_name.clone();
                failed.update_command = update_command_for(method, selected.asset_name.as_deref());
                failed.can_install = true;
                failed.progress = UpdateProgress::new(size, Some(size));
                self.set_status(failed.clone(), Some(selected.clone()));
                failed
            }
        }
    }

    /// Downloads the AppImage update into the persistent cache with progress.
    pub async fn download_update(self: &Arc<Self>) -> UpdateStatus {
        let Some(_guard) = self.try_busy() else {
            return self.snapshot();
        };
        let prefs = self.preferences();
        let current = env!("CARGO_PKG_VERSION");
        let method = detect_install_method();
        self.update_status(|status| {
            status.phase = "checking".into();
            status.prefs = prefs.clone();
            status.error_code = None;
            status.error_detail = None;
            status.progress = UpdateProgress::default();
        });
        let client = match build_client(current, DOWNLOAD_TIMEOUT) {
            Ok(client) => client,
            Err(error) => {
                let status = failed_view(current, &method, &prefs, &error);
                self.set_status(status.clone(), None);
                return status;
            }
        };
        let outcome = check_detailed(
            &client,
            current,
            lxhub_core::REPO_URL,
            &api_base(),
            &method,
            &prefs,
        )
        .await;
        let mut status = outcome.status;
        refresh_rollback_fields(&mut status, &method);
        if status.phase != "available" {
            self.set_status(status.clone(), outcome.selected);
            return status;
        }
        let Some(selected) = outcome.selected.clone() else {
            self.set_status(status, None);
            return self.snapshot();
        };
        if !status.can_install {
            // Package-manager installs that cannot self-update report the
            // package-manager command instead.
            self.set_status(status.clone(), outcome.selected);
            return status;
        }
        if method.is_native_package() {
            return self
                .download_native_package(&client, &method, &selected, &prefs, current)
                .await;
        }
        if let Some(root) = cache_root()
            && let Some((meta, path)) = cached_version_for_root(&root, &selected.version)
            && let Ok(info) = fs::metadata(&path)
        {
            apply_cached_status(&mut status, &meta, info.len());
            self.set_status(status.clone(), outcome.selected);
            return status;
        }
        let Some(app) = self.app_handle() else {
            let error = UpdateError::InstallFailed(
                "the updater plugin requires the running application window".into(),
            );
            let failed = failed_view(current, &method, &prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        };
        let Some(latest_json_url) = selected.latest_json_url.clone() else {
            let error =
                UpdateError::NoUpdaterManifest("release does not publish latest.json".into());
            let failed = failed_view(current, &method, &prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        };
        self.update_status(|entry| {
            entry.phase = "downloading".into();
            entry.latest_version = Some(selected.version.clone());
            entry.release_notes = selected.notes.clone();
            entry.release_url = selected.release_url.clone();
            entry.release_name = selected.release_name.clone();
            entry.published_at = selected.published_at.clone();
            entry.asset_name = selected.asset_name.clone();
            entry.can_install = true;
            entry.progress = UpdateProgress::default();
            entry.error_code = None;
            entry.error_detail = None;
        });
        if let Ok(mut slot) = self.selected.lock() {
            *slot = Some(selected.clone());
        }
        match self
            .plugin_download_and_store(&app, &method, &selected, &latest_json_url)
            .await
        {
            Ok(path) => {
                let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let mut done = self.snapshot();
                done.phase = "downloaded".into();
                done.can_install = true;
                done.error_code = None;
                done.error_detail = None;
                done.progress = UpdateProgress::new(size, Some(size));
                refresh_rollback_fields(&mut done, &method);
                self.set_status(done.clone(), Some(selected));
                done
            }
            Err(error) => {
                log_update(&format!(
                    "download failed [{}]: {}",
                    error.log_label(),
                    error.detail()
                ));
                let mut failed = failed_view(current, &method, &prefs, &error);
                if matches!(error, UpdateError::Cancelled) {
                    failed.phase = "cancelled".into();
                    failed.error_code = Some("cancelled".into());
                    failed.error_detail = Some("update download cancelled".into());
                } else {
                    // Keep the discovered update visible beside the error.
                    failed.latest_version = Some(selected.version.clone());
                    failed.release_notes = selected.notes.clone();
                    failed.release_url = selected.release_url.clone();
                    failed.release_name = selected.release_name.clone();
                    failed.asset_name = selected.asset_name.clone();
                    failed.can_install = true;
                }
                failed.progress = self.snapshot().progress;
                self.set_status(failed.clone(), None);
                failed
            }
        }
    }

    /// Installs the selected AppImage update using `tauri-plugin-updater`.
    pub async fn install_update(self: &Arc<Self>) -> UpdateStatus {
        let Some(_guard) = self.try_busy() else {
            return self.snapshot();
        };
        let prefs = self.preferences();
        let current = env!("CARGO_PKG_VERSION");
        let method = detect_install_method();
        self.update_status(|status| {
            status.phase = "checking".into();
            status.prefs = prefs.clone();
            status.error_code = None;
            status.error_detail = None;
            status.progress = UpdateProgress::default();
        });
        let client = match build_client(current, DOWNLOAD_TIMEOUT) {
            Ok(client) => client,
            Err(error) => {
                let status = failed_view(current, &method, &prefs, &error);
                self.set_status(status.clone(), None);
                return status;
            }
        };
        let outcome = check_detailed(
            &client,
            current,
            lxhub_core::REPO_URL,
            &api_base(),
            &method,
            &prefs,
        )
        .await;
        let mut status = outcome.status;
        refresh_rollback_fields(&mut status, &method);
        if status.phase == "up_to_date" || status.phase == "failed" {
            self.set_status(status.clone(), outcome.selected);
            return status;
        }
        if !method.can_self_install() {
            let error = UpdateError::InstallFailed(format!(
                "automatic installation is not available for '{}' installations; use the package manager or release page",
                method.label()
            ));
            let mut failed = failed_view(current, &method, &prefs, &error);
            failed.latest_version = status.latest_version.clone();
            failed.release_url = status.release_url.clone();
            failed.release_name = status.release_name.clone();
            failed.release_notes = status.release_notes.clone();
            failed.published_at = status.published_at.clone();
            failed.asset_name = status.asset_name.clone();
            failed.update_command = status.update_command.clone();
            failed.can_install = false;
            log_update(&format!(
                "install failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            self.set_status(failed.clone(), None);
            return failed;
        }
        let Some(selected) = outcome.selected.clone() else {
            self.set_status(status, outcome.selected);
            return self.snapshot();
        };
        if method.is_native_package() {
            return self
                .install_native_update(&client, &method, &selected, &prefs, current)
                .await;
        }
        if !status.can_install {
            let error = UpdateError::NoUpdaterManifest(
                "release does not publish latest.json and a matching .sig signature".into(),
            );
            let failed = failed_view(current, &method, &prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        }
        let Some(app) = self.app_handle() else {
            let error = UpdateError::InstallFailed(
                "the updater plugin requires the running application window".into(),
            );
            let failed = failed_view(current, &method, &prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        };
        let InstallMethod::AppImage(target) = &method else {
            unreachable!("can_self_install only allows AppImage");
        };
        let target = target.clone();
        let Some(latest_json_url) = selected.latest_json_url.clone() else {
            let error =
                UpdateError::NoUpdaterManifest("release does not publish latest.json".into());
            let failed = failed_view(current, &method, &prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        };
        let update =
            match plugin_check_update(&app, &latest_json_url, &target, &selected.version).await {
                Ok(update) => update,
                Err(error) => {
                    log_update(&format!(
                        "install failed [{}]: {}",
                        error.log_label(),
                        error.detail()
                    ));
                    let failed = failed_view(current, &method, &prefs, &error);
                    self.set_status(failed.clone(), None);
                    return failed;
                }
            };
        // Use the cached package when present; otherwise download it now.
        let cache_root = cache_root();
        let cached = cache_root
            .as_ref()
            .and_then(|root| cached_version_for_root(root, &selected.version));
        let bytes = if let Some((meta, path)) = cached.as_ref() {
            if meta.version == selected.version {
                match fs::read(path) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        let error = UpdateError::InstallFailed(format!(
                            "cannot read cached update {}: {err}",
                            path.display()
                        ));
                        let failed = failed_view(current, &method, &prefs, &error);
                        self.set_status(failed.clone(), None);
                        return failed;
                    }
                }
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let bytes = if bytes.is_empty() {
            self.update_status(|entry| {
                entry.phase = "downloading".into();
                entry.latest_version = Some(selected.version.clone());
                entry.release_notes = selected.notes.clone();
                entry.release_url = selected.release_url.clone();
                entry.release_name = selected.release_name.clone();
                entry.published_at = selected.published_at.clone();
                entry.asset_name = selected.asset_name.clone();
                entry.progress = UpdateProgress::default();
            });
            match self
                .plugin_download_and_store(&app, &method, &selected, &latest_json_url)
                .await
            {
                Ok(path) => match fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        let error = UpdateError::InstallFailed(format!(
                            "cannot read downloaded update: {err}"
                        ));
                        let failed = failed_view(current, &method, &prefs, &error);
                        self.set_status(failed.clone(), None);
                        return failed;
                    }
                },
                Err(error) => {
                    log_update(&format!(
                        "install download failed [{}]: {}",
                        error.log_label(),
                        error.detail()
                    ));
                    let mut failed = failed_view(current, &method, &prefs, &error);
                    if matches!(error, UpdateError::Cancelled) {
                        failed.phase = "cancelled".into();
                        failed.error_code = Some("cancelled".into());
                        failed.error_detail = Some("update download cancelled".into());
                    }
                    self.set_status(failed.clone(), None);
                    return failed;
                }
            }
        } else {
            bytes
        };
        self.update_status(|entry| {
            entry.phase = "verifying".into();
            entry.progress = UpdateProgress::new(bytes.len() as u64, Some(bytes.len() as u64));
        });
        if let Err(error) = update.verify(&bytes) {
            let mapped = map_plugin_error(error);
            if let Some(root) = cache_root.as_ref() {
                remove_cache_version(root, &selected.version);
            }
            log_update(&format!(
                "signature verification failed [{}]: {}",
                mapped.log_label(),
                mapped.detail()
            ));
            let failed = failed_view(current, &method, &prefs, &mapped);
            self.set_status(failed.clone(), None);
            return failed;
        }
        if let Some(expected_sha) = selected.asset_sha256.as_deref() {
            let actual = sha256_hex(&bytes);
            if actual != expected_sha.to_ascii_lowercase() {
                if let Some(root) = cache_root.as_ref() {
                    remove_cache_version(root, &selected.version);
                }
                let error = UpdateError::SignatureInvalid(format!(
                    "SHA-256 mismatch for {} (expected {expected_sha}, got {actual})",
                    selected.asset_name.as_deref().unwrap_or("update asset")
                ));
                let failed = failed_view(current, &method, &prefs, &error);
                self.set_status(failed.clone(), None);
                return failed;
            }
        }
        if bytes.len() < 4 || &bytes[..4] != b"\x7fELF" {
            if let Some(root) = cache_root.as_ref() {
                remove_cache_version(root, &selected.version);
            }
            let error = UpdateError::SignatureInvalid(
                "downloaded update is not a valid AppImage/ELF binary".into(),
            );
            let failed = failed_view(current, &method, &prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        }
        // Back up the running AppImage before the plugin replaces it.
        let backup_target = if let InstallMethod::AppImage(path) = &method {
            path.clone()
        } else {
            target.clone()
        };
        if let Err(error) = create_appimage_backup(&backup_target, current) {
            log_update(&format!(
                "install failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            let failed = failed_view(current, &method, &prefs, &error);
            self.set_status(failed.clone(), None);
            return failed;
        }
        self.update_status(|entry| {
            entry.phase = "installing".into();
            entry.progress = UpdateProgress::new(bytes.len() as u64, Some(bytes.len() as u64));
        });
        if let Err(error) = update.install(&bytes) {
            let mapped = map_plugin_error(error);
            log_update(&format!(
                "install failed [{}]: {}",
                mapped.log_label(),
                mapped.detail()
            ));
            let failed = failed_view(current, &method, &prefs, &mapped);
            self.set_status(failed.clone(), None);
            return failed;
        }
        if let Some(root) = cache_root.as_ref() {
            remove_cache_version(root, &selected.version);
        }
        let mut installed = empty_view("installed_restart_required", current, &method, &prefs);
        installed.latest_version = Some(selected.version.clone());
        installed.release_url = selected.release_url.clone();
        installed.release_name = selected.release_name.clone();
        installed.release_notes = selected.notes.clone();
        installed.published_at = selected.published_at.clone();
        installed.asset_name = selected.asset_name.clone();
        installed.can_restart = true;
        installed.progress = UpdateProgress::new(bytes.len() as u64, Some(bytes.len() as u64));
        refresh_rollback_fields(&mut installed, &method);
        self.set_status(installed.clone(), None);
        log_update(&format!(
            "installed AppImage update {} -> {} via tauri-plugin-updater",
            target.display(),
            selected.version
        ));
        installed
    }

    /// Restores the previous AppImage version from the sibling backup.
    pub fn rollback_update(self: &Arc<Self>) -> UpdateStatus {
        let Some(_guard) = self.try_busy() else {
            return self.snapshot();
        };
        let prefs = self.preferences();
        let current = env!("CARGO_PKG_VERSION");
        let method = detect_install_method();
        self.update_status(|status| {
            status.phase = "rolling_back".into();
            status.prefs = prefs.clone();
            status.error_code = None;
            status.error_detail = None;
        });
        let status = rollback_for_method(current, &prefs, &method);
        self.set_status(status.clone(), None);
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use std::thread;

    fn release(tag: &str, prerelease: bool, draft: bool) -> Release {
        Release {
            tag_name: tag.into(),
            name: Some(format!("LX-Hub-Next {tag}")),
            body: Some("- Fixed updates".into()),
            html_url: format!("https://github.com/Atom-66/LX-Hub-Next/releases/tag/{tag}"),
            draft,
            prerelease,
            published_at: Some("2026-12-22T00:00:00Z".into()),
            assets: vec![],
        }
    }

    fn asset(name: &str, size: u64) -> ReleaseAsset {
        ReleaseAsset {
            name: name.into(),
            size,
            url: "https://api.github.com/repos/Atom-66/LX-Hub-Next/releases/assets/1".into(),
            browser_download_url: format!(
                "https://github.com/Atom-66/LX-Hub-Next/releases/download/v0.1.3/{name}"
            ),
        }
    }

    const REPO: &str = "https://github.com/Atom-66/LX-Hub-Next";

    // Test-only minisign key and signature for `sample_elf()` version 0.1.3.
    const TEST_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDJGNUU2MkY4RkRFNkVFQUQKUldTdDd1YjkrR0plTCtJQlpPVDlvNktYVERDMTJNeXNZVjdLREJQZ05Ib3FWOHRkMVBGNEtrNSsK";
    const TEST_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTdDd1YjkrR0plTDV0SkNUV2Q5dDJFd2Z5eTBhMnJYcy9wTTJHb1pxWlYwS0pIQ2hOQ0JXaTJOMndOcTEvODluSElYRmc0TTBaYWxhSnBVTmduYktuZG9HQnRrMDhxU2djPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3OTc1NTc1CWZpbGU6c2FtcGxlLmJpbgl2ZXJzaW9uOjAuMS4zCmhYQ1lCcWVwcTljZFh5K2FiTm5MMkdvMnF5ZGJTZ1VNaEMxK1lQS29nQndzV2tOTTUvTmcveUcxWXZMa0VncjFrVUc0K3I1UTNsVFJpdHEyVUJaV0JRPT0K";

    fn prefs() -> UpdatePreferences {
        UpdatePreferences::default()
    }

    #[test]
    fn repository_url_is_validated() {
        assert_eq!(
            parse_repository("https://github.com/Atom-66/LX-Hub-Next").unwrap(),
            ("Atom-66".to_string(), "LX-Hub-Next".to_string())
        );
        assert_eq!(
            releases_api_url("https://github.com/Atom-66/LX-Hub-Next/").unwrap(),
            "https://api.github.com/repos/Atom-66/LX-Hub-Next/releases?per_page=50"
        );
        for bad in [
            "",
            "https://gitlab.com/Atom-66/LX-Hub-Next",
            "https://github.com/Atom-66",
            "https://github.com/Atom-66/LX-Hub-Next/extra",
            "https://github.com/bad owner/repo",
        ] {
            let err = parse_repository(bad).unwrap_err();
            assert_eq!(err.code(), "invalid_repository", "{bad}");
        }
    }

    #[test]
    fn semver_tags_with_and_without_prefix_compare_correctly() {
        let current = parse_tag_version("0.1.1").unwrap();
        let releases = vec![
            release("v0.1.3", false, false),
            release("v0.1.2", false, false),
            release("0.1.0", false, false),
        ];
        let selected = select_release(&current, releases, ReleaseChannel::Stable).unwrap();
        assert_eq!(selected.version.to_string(), "0.1.3");
    }

    #[test]
    fn drafts_and_prereleases_are_ignored_for_stable() {
        let current = parse_tag_version("0.1.1").unwrap();
        let releases = vec![
            release("v9.0.0", false, true),
            release("v2.0.0-rc.1", true, false),
            release("v0.2.0", false, false),
        ];
        let selected = select_release(&current, releases, ReleaseChannel::Stable).unwrap();
        assert_eq!(selected.version.to_string(), "0.2.0");
    }

    #[test]
    fn prerelease_channel_selects_newest_prerelease() {
        let current = parse_tag_version("0.1.1").unwrap();
        let releases = vec![
            release("v0.2.0", false, false),
            release("v0.3.0-rc.1", true, false),
            release("v0.4.0", true, true),
        ];
        let stable = select_release(&current, releases.clone(), ReleaseChannel::Stable).unwrap();
        assert_eq!(stable.version.to_string(), "0.2.0");
        let pre = select_release(&current, releases, ReleaseChannel::Prerelease).unwrap();
        assert_eq!(pre.version.to_string(), "0.3.0-rc.1");
    }

    #[test]
    fn prerelease_installs_can_see_newer_prereleases() {
        let current = parse_tag_version("0.2.0-rc.1").unwrap();
        let releases = vec![
            release("v0.2.0-rc.2", true, false),
            release("v0.1.9", false, false),
        ];
        let selected = select_release(&current, releases, ReleaseChannel::Prerelease).unwrap();
        assert_eq!(selected.version.to_string(), "0.2.0-rc.2");
    }

    #[test]
    fn no_published_releases_is_its_own_error() {
        let current = parse_tag_version("0.1.1").unwrap();
        let err = select_release(&current, vec![], ReleaseChannel::Stable).unwrap_err();
        assert_eq!(err.code(), "no_releases");
        let err = select_release(
            &current,
            vec![release("v2.0.0-rc.1", true, false)],
            ReleaseChannel::Stable,
        )
        .unwrap_err();
        assert_eq!(err.code(), "no_releases");
    }

    #[test]
    fn malformed_json_and_html_are_invalid_responses() {
        assert_eq!(
            release_api_payload("not json").unwrap_err().code(),
            "invalid_response"
        );
        assert_eq!(
            release_api_payload("<html>proxy</html>")
                .unwrap_err()
                .code(),
            "invalid_response"
        );
        assert!(release_api_payload("[]").unwrap().is_empty());
    }

    #[test]
    fn http_errors_are_classified_precisely() {
        let mut headers = HeaderMap::new();
        assert_eq!(
            classify_http(404, &headers, r#"{"message":"Not Found"}"#).code(),
            "invalid_repository"
        );
        assert_eq!(
            classify_http(503, &headers, r#"{"message":"unavailable"}"#).code(),
            "github_unavailable"
        );
        headers.insert("x-ratelimit-remaining", "0".parse().unwrap());
        headers.insert("x-ratelimit-reset", "1797916242".parse().unwrap());
        assert_eq!(
            classify_http(403, &headers, r#"{"message":"API rate limit exceeded"}"#).code(),
            "rate_limited"
        );
        assert_eq!(
            classify_http(429, &HeaderMap::new(), "").code(),
            "rate_limited"
        );
        assert_eq!(
            classify_http(403, &HeaderMap::new(), r#"{"message":"Forbidden"}"#).code(),
            "github_unavailable"
        );
        assert_eq!(
            classify_http(200, &HeaderMap::new(), "ok").code(),
            "invalid_response"
        );
    }

    #[test]
    fn transport_errors_are_classified_precisely() {
        assert_eq!(
            classify_reqwest_message(
                "error sending request: invalid peer certificate: UnknownIssuer",
                false,
                false
            )
            .code(),
            "tls_certificate"
        );
        assert_eq!(
            classify_reqwest_message("dns error: failed to lookup address", false, true).code(),
            "offline"
        );
        assert_eq!(
            classify_reqwest_message("operation timed out", true, false).code(),
            "offline"
        );
        assert_eq!(
            classify_reqwest_message("too many redirects", false, false).code(),
            "github_unavailable"
        );
    }

    #[test]
    fn artifact_selection_matches_variant_and_arch() {
        let mut rel = release("v0.1.3", false, false);
        rel.assets = vec![
            asset("LX-Hub-Next_0.1.3_amd64.AppImage", 12_000_000),
            asset("LX-Hub-Next_0.1.3_arm64.AppImage", 12_000_000),
            asset("LX-Hub-Next_0.1.3_amd64.deb", 9_000_000),
            asset("LX-Hub-Next-0.1.3-1.x86_64.rpm", 8_000_000),
            asset("lx-hub-next-0.1.3-src.tar.gz", 2_000_000),
            asset("SHA256SUMS.txt", 500),
            asset("update-manifest.json", 900),
        ];
        let mut sums = HashMap::new();
        sums.insert(
            "LX-Hub-Next_0.1.3_amd64.AppImage".to_string(),
            "a".repeat(64),
        );
        let app = select_asset_by_name(&rel, "linux_appimage", "x86_64", &sums).unwrap();
        assert_eq!(app.name, "LX-Hub-Next_0.1.3_amd64.AppImage");
        assert!(app.sha256.is_some());
        let deb = select_asset_by_name(&rel, "linux_deb", "x86_64", &sums).unwrap();
        assert_eq!(deb.name, "LX-Hub-Next_0.1.3_amd64.deb");
        let rpm = select_asset_by_name(&rel, "linux_rpm", "x86_64", &sums).unwrap();
        assert_eq!(rpm.name, "LX-Hub-Next-0.1.3-1.x86_64.rpm");
        let source = select_asset_by_name(&rel, "source", "x86_64", &sums).unwrap();
        assert_eq!(source.name, "lx-hub-next-0.1.3-src.tar.gz");
        let err = select_asset_by_name(&rel, "linux_appimage", "riscv64", &sums).unwrap_err();
        assert_eq!(err.code(), "no_compatible_package");
    }

    #[test]
    fn manifest_selection_rejects_missing_or_bad_artifacts() {
        let mut rel = release("v0.1.3", false, false);
        rel.assets = vec![asset("LX-Hub-Next_0.1.3_amd64.AppImage", 1000)];
        let manifest = UpdateManifest {
            version: "0.1.3".into(),
            tag: "v0.1.3".into(),
            notes: None,
            artifacts: vec![ManifestArtifact {
                filename: "LX-Hub-Next_0.1.3_amd64.AppImage".into(),
                os: "linux".into(),
                arch: "x86_64".into(),
                variant: "linux_appimage".into(),
                sha256: "b".repeat(64),
                size: 1000,
                signature: None,
            }],
        };
        let selected =
            select_asset_from_manifest(&manifest, &rel, "linux_appimage", "x86_64").unwrap();
        assert_eq!(selected.sha256.as_deref(), Some("b".repeat(64).as_str()));
        let err = select_asset_from_manifest(&manifest, &rel, "linux_deb", "x86_64").unwrap_err();
        assert_eq!(err.code(), "no_compatible_package");

        let mut bad = manifest.clone();
        bad.artifacts[0].sha256 = "zz".into();
        let err = select_asset_from_manifest(&bad, &rel, "linux_appimage", "x86_64").unwrap_err();
        assert_eq!(err.code(), "invalid_response");
    }

    #[test]
    fn checksums_file_parser_reads_gnu_and_bsd_formats() {
        let hash = "c".repeat(64);
        let text = format!(
            "{hash}  LX-Hub-Next_0.1.3_amd64.AppImage\n{hash} *other.deb\n# comment\nbad line\n"
        );
        let map = parse_checksums(&text);
        assert_eq!(map.get("LX-Hub-Next_0.1.3_amd64.AppImage"), Some(&hash));
        assert_eq!(map.get("other.deb"), Some(&hash));
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn install_method_maps_to_expected_commands_and_variants() {
        assert_eq!(
            InstallMethod::AppImage(PathBuf::from("/x")).asset_variant(),
            Some("linux_appimage")
        );
        assert_eq!(InstallMethod::Arch.asset_variant(), Some("linux_arch"));
        assert_eq!(InstallMethod::Deb.asset_variant(), Some("linux_deb"));
        assert_eq!(InstallMethod::Rpm.asset_variant(), Some("linux_rpm"));
        assert_eq!(InstallMethod::Aur.asset_variant(), None);
        assert!(InstallMethod::AppImage(PathBuf::from("/x")).can_self_install());
        assert!(InstallMethod::Arch.can_self_install());
        assert!(InstallMethod::Deb.can_self_install());
        assert!(InstallMethod::Rpm.can_self_install());
        assert!(!InstallMethod::Aur.can_self_install());
        assert!(!InstallMethod::SourceInstaller.can_self_install());
        assert!(!InstallMethod::DevBuild.can_self_install());
        assert!(!InstallMethod::Unknown.can_self_install());
        assert!(
            update_command_for(
                &InstallMethod::Arch,
                Some("lx-hub-next-0.1.3-1-x86_64.pkg.tar.zst")
            )
            .unwrap()
            .contains("pacman -U")
        );
        assert!(
            update_command_for(&InstallMethod::Deb, Some("lx-hub_0.1.3_amd64.deb"))
                .unwrap()
                .contains("apt install")
        );
        assert!(
            update_command_for(&InstallMethod::Rpm, None)
                .unwrap()
                .contains("dnf install")
        );
        assert_eq!(
            update_command_for(&InstallMethod::Aur, None).as_deref(),
            Some("yay -S lxhub-git")
        );
        assert_eq!(
            update_command_for(&InstallMethod::AppImage(PathBuf::from("/x")), None),
            None
        );
    }

    // ---- Mock HTTP server for end-to-end updater tests --------------------

    struct MockServer {
        base: String,
        addr: String,
        shutdown: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.shutdown.store(true, AtomicOrdering::SeqCst);
            if let Ok(stream) = std::net::TcpStream::connect(&self.addr) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn start_mock(
        handler: impl Fn(&str, &str) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + 'static,
    ) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{addr}");
        let base_for_handler = base.clone();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_thread = shutdown.clone();
        let handle = thread::spawn(move || {
            while !shutdown_thread.load(AtomicOrdering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        let mut buf = [0u8; 8192];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let request = String::from_utf8_lossy(&buf[..n]);
                        let path = request
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let (status, headers, body) = handler(path, &base_for_handler);
                        let reason = match status {
                            200 => "OK",
                            302 => "Found",
                            403 => "Forbidden",
                            404 => "Not Found",
                            429 => "Too Many Requests",
                            500 => "Internal Server Error",
                            _ => "Status",
                        };
                        let mut response = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                            body.len()
                        );
                        for (key, value) in headers {
                            response.push_str(&format!("{key}: {value}\r\n"));
                        }
                        response.push_str("\r\n");
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.write_all(&body);
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        MockServer {
            base,
            addr: addr.to_string(),
            shutdown,
            handle: Some(handle),
        }
    }

    fn sample_elf() -> Vec<u8> {
        let mut bytes = vec![0u8; 4096];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 2;
        bytes[5] = 1;
        bytes
    }

    fn manifest_json(version: &str, asset_name: &str, asset_size: u64, sha: &str) -> Vec<u8> {
        serde_json::json!({
            "version": version,
            "tag": format!("v{version}"),
            "artifacts": [
                {
                    "filename": asset_name,
                    "os": "linux",
                    "arch": "x86_64",
                    "variant": "linux_appimage",
                    "sha256": sha,
                    "size": asset_size
                },
                {
                    "filename": format!("lx-hub-{version}-src.tar.gz"),
                    "os": "linux",
                    "arch": "x86_64",
                    "variant": "source",
                    "sha256": "e".repeat(64),
                    "size": 1234
                }
            ]
        })
        .to_string()
        .into_bytes()
    }

    fn latest_json_payload(
        base: &str,
        version: &str,
        asset_name: &str,
        signature: &str,
    ) -> Vec<u8> {
        serde_json::json!({
            "version": version,
            "notes": "Updater fixes",
            "pub_date": "2026-12-22T00:00:00Z",
            "platforms": {
                "linux-x86_64": {
                    "signature": signature,
                    "url": format!("{base}/asset/{asset_name}")
                }
            }
        })
        .to_string()
        .into_bytes()
    }

    fn mock_release_payload(
        base: &str,
        asset_name: &str,
        asset_size: u64,
        sha: &str,
        signature: &str,
    ) -> Vec<u8> {
        let manifest = manifest_json("0.1.3", asset_name, asset_size, sha);
        let latest = latest_json_payload(base, "0.1.3", asset_name, signature);
        serde_json::to_vec(&serde_json::json!([{
            "tag_name": "v0.1.3",
            "name": "LX-Hub-Next 0.1.3",
            "body": "## Changes\n- Updater fixes",
            "html_url": "https://github.com/Atom-66/LX-Hub-Next/releases/tag/v0.1.3",
            "draft": false,
            "prerelease": false,
            "published_at": "2026-12-22T00:00:00Z",
            "assets": [
                {
                    "name": asset_name,
                    "size": asset_size,
                    "url": format!("{base}/asset/{asset_name}"),
                    "browser_download_url": format!("{base}/asset/{asset_name}")
                },
                {
                    "name": format!("{asset_name}.sig"),
                    "size": signature.len(),
                    "url": format!("{base}/asset/{asset_name}.sig"),
                    "browser_download_url": format!("{base}/asset/{asset_name}.sig")
                },
                {
                    "name": "latest.json",
                    "size": latest.len(),
                    "url": format!("{base}/latest.json"),
                    "browser_download_url": format!("{base}/latest.json")
                },
                {
                    "name": "update-manifest.json",
                    "size": manifest.len(),
                    "url": format!("{base}/manifest"),
                    "browser_download_url": format!("{base}/manifest")
                },
                {
                    "name": "SHA256SUMS.txt",
                    "size": 100,
                    "url": format!("{base}/sums"),
                    "browser_download_url": format!("{base}/sums")
                },
                {
                    "name": "lx-hub-0.1.3-src.tar.gz",
                    "size": 1234,
                    "url": format!("{base}/asset/lx-hub-0.1.3-src.tar.gz"),
                    "browser_download_url": format!("{base}/asset/lx-hub-0.1.3-src.tar.gz")
                }
            ]
        }]))
        .unwrap()
    }

    #[test]
    fn end_to_end_check_and_appimage_install_against_mock_github() {
        let elf = sample_elf();
        let sha = sha256_hex(&elf);
        let elf_for_server = elf.clone();
        let sha_for_server = sha.clone();
        let server = start_mock(move |path, base| match path {
            p if p.starts_with("/repos/Atom-66/LX-Hub-Next/releases") => (
                200,
                vec![("Content-Type".into(), "application/json".into())],
                mock_release_payload(
                    base,
                    "LX-Hub-Next_0.1.3_amd64.AppImage",
                    elf_for_server.len() as u64,
                    &sha_for_server,
                    TEST_SIG,
                ),
            ),
            "/manifest" => (
                200,
                vec![],
                manifest_json(
                    "0.1.3",
                    "LX-Hub-Next_0.1.3_amd64.AppImage",
                    elf_for_server.len() as u64,
                    &sha_for_server,
                ),
            ),
            "/latest.json" => (
                200,
                vec![],
                latest_json_payload(base, "0.1.3", "LX-Hub-Next_0.1.3_amd64.AppImage", TEST_SIG),
            ),
            "/sums" => (
                200,
                vec![],
                format!("{sha_for_server}  LX-Hub-Next_0.1.3_amd64.AppImage\n").into_bytes(),
            ),
            p if p.starts_with("/asset/") => (200, vec![], elf_for_server.clone()),
            _ => (404, vec![], b"{\"message\":\"Not Found\"}".to_vec()),
        });

        // Check on 0.1.1 reports update available with notes and installable AppImage.
        let client = build_client("0.1.1", CHECK_TIMEOUT).unwrap();
        let method = InstallMethod::AppImage(PathBuf::from("/tmp/LX-Hub.AppImage"));
        let check = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &server.base,
            &method,
            &prefs(),
        ));
        assert_eq!(check.phase, "available");
        assert_eq!(check.latest_version.as_deref(), Some("0.1.3"));
        assert_eq!(check.error_code, None);
        assert!(check.can_install);
        assert_eq!(
            check.asset_name.as_deref(),
            Some("LX-Hub-Next_0.1.3_amd64.AppImage")
        );
        assert!(check.release_notes.unwrap().contains("Updater fixes"));

        // Up-to-date check on 0.1.3.
        let up_to_date = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.3",
            REPO,
            &server.base,
            &method,
            &prefs(),
        ));
        assert_eq!(up_to_date.phase, "up_to_date");

        // Deb install selects the deb asset instead of the AppImage.
        let deb_client = build_client("0.1.1", CHECK_TIMEOUT).unwrap();
        let deb_view = tauri::async_runtime::block_on(check_with(
            &deb_client,
            "0.1.1",
            REPO,
            &server.base,
            &InstallMethod::Deb,
            &prefs(),
        ));
        assert_eq!(deb_view.phase, "failed");
        assert_eq!(
            deb_view.error_code.as_deref(),
            Some("no_compatible_package")
        );
        assert!(
            deb_view
                .update_command
                .as_deref()
                .unwrap()
                .contains("apt install")
        );

        // AUR / package-manager installs report the update and the correct
        // command instead of failing with no_compatible_package.
        for (method, expected) in [
            (InstallMethod::Aur, "yay -S lxhub-git"),
            (InstallMethod::SourceInstaller, "git pull && ./install.sh"),
        ] {
            let view = tauri::async_runtime::block_on(check_with(
                &client,
                "0.1.1",
                REPO,
                &server.base,
                &method,
                &prefs(),
            ));
            assert_eq!(view.phase, "available", "{method:?}");
            assert_eq!(view.error_code, None);
            assert!(!view.can_install);
            assert!(view.release_notes.is_some());
            if matches!(method, InstallMethod::Aur) {
                assert_eq!(view.update_command.as_deref(), Some(expected));
                assert_eq!(view.asset_name, None);
            } else {
                assert!(
                    view.update_command
                        .as_deref()
                        .unwrap()
                        .contains("install.sh")
                );
            }
        }

        let unknown = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &server.base,
            &InstallMethod::Unknown,
            &prefs(),
        ));
        assert_eq!(unknown.phase, "available");
        assert_eq!(
            unknown.update_command.as_deref(),
            Some("Download the package from the release page")
        );

        // Full install path replaces the target atomically.
        let temp_dir =
            std::env::temp_dir().join(format!("lxhub-update-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();
        let target = temp_dir.join("LX-Hub.AppImage");
        fs::write(&target, b"old appimage").unwrap();
        let install_method = InstallMethod::AppImage(target.clone());
        let installed = tauri::async_runtime::block_on(async {
            let releases = fetch_releases(&client, REPO, &server.base).await.unwrap();
            let selected = select_release(
                &semver::Version::parse("0.1.1").unwrap(),
                releases,
                ReleaseChannel::Stable,
            )
            .unwrap();
            let release = selected.release;
            let manifest = fetch_manifest(&client, &release).await.unwrap();
            let asset = resolve_asset(
                &client,
                &install_method,
                "x86_64",
                &release,
                manifest.as_ref(),
            )
            .await
            .unwrap();
            assert_eq!(asset.name, "LX-Hub-Next_0.1.3_amd64.AppImage");
            download_and_replace_appimage(&client, &asset, &target)
                .await
                .unwrap();
            true
        });
        assert!(installed);
        assert_eq!(fs::read(&target).unwrap(), elf);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o111,
                0o111
            );
        }

        // Corrupted checksum must never overwrite the working install.
        let bad_asset = SelectedAsset {
            name: "LX-Hub-Next_0.1.3_amd64.AppImage".into(),
            url: format!("{}/asset/LX-Hub-Next_0.1.3_amd64.AppImage", server.base),
            size: Some(elf.len() as u64),
            sha256: Some("0".repeat(64)),
        };
        let err = tauri::async_runtime::block_on(download_and_replace_appimage(
            &client, &bad_asset, &target,
        ))
        .unwrap_err();
        assert_eq!(err.code(), "download_failed");
        assert_eq!(fs::read(&target).unwrap(), elf);
        let leftovers: Vec<_> = fs::read_dir(&temp_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn mock_check_reports_precise_errors() {
        let client = build_client("0.1.1", CHECK_TIMEOUT).unwrap();

        let empty_server = start_mock(|_, _| (200, vec![], b"[]".to_vec()));
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &empty_server.base,
            &InstallMethod::Deb,
            &prefs(),
        ));
        assert_eq!(view.phase, "failed");
        assert_eq!(view.error_code.as_deref(), Some("no_releases"));

        let rate_server = start_mock(|_, _| {
            (
                403,
                vec![("x-ratelimit-remaining".into(), "0".into())],
                b"{\"message\":\"API rate limit exceeded\"}".to_vec(),
            )
        });
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &rate_server.base,
            &InstallMethod::Deb,
            &prefs(),
        ));
        assert_eq!(view.error_code.as_deref(), Some("rate_limited"));

        let not_found = start_mock(|_, _| (404, vec![], b"{\"message\":\"Not Found\"}".to_vec()));
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &not_found.base,
            &InstallMethod::Deb,
            &prefs(),
        ));
        assert_eq!(view.error_code.as_deref(), Some("invalid_repository"));

        let invalid = start_mock(|_, _| (200, vec![], b"<html>oops</html>".to_vec()));
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &invalid.base,
            &InstallMethod::Deb,
            &prefs(),
        ));
        assert_eq!(view.error_code.as_deref(), Some("invalid_response"));
    }

    #[test]
    fn mock_check_follows_redirect_for_release_list() {
        let redirect_server = start_mock(|path, _| {
            if path.starts_with("/repos/Atom-66/LX-Hub-Next/releases?per_page=50") {
                (302, vec![("Location".into(), "/final".into())], vec![])
            } else if path == "/final" {
                (200, vec![], b"[]".to_vec())
            } else {
                (404, vec![], vec![])
            }
        });
        let client = build_client("0.1.1", CHECK_TIMEOUT).unwrap();
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &redirect_server.base,
            &InstallMethod::Deb,
            &prefs(),
        ));
        assert_eq!(view.phase, "failed");
        assert_eq!(view.error_code.as_deref(), Some("no_releases"));
    }

    /// Live integration test against the real GitHub Releases API. Run with:
    /// `cargo test -p lxhub-gui update::tests::live_github -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_github_release_check() {
        let client = build_client(env!("CARGO_PKG_VERSION"), CHECK_TIMEOUT).unwrap();
        let method = InstallMethod::AppImage(PathBuf::from("/tmp/LX-Hub.AppImage"));
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            env!("CARGO_PKG_VERSION"),
            lxhub_core::REPO_URL,
            &api_base(),
            &method,
            &prefs(),
        ));
        println!(
            "live update check: {}",
            serde_json::to_string_pretty(&view).unwrap()
        );
        assert_ne!(view.phase, "failed", "{:?}", view.error_detail);
    }

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("lxhub-update-{tag}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn settings_roundtrip_and_validation() {
        let dir = unique_temp_dir("settings");
        let path = dir.join("updates.json");
        assert_eq!(load_preferences_from(&path).unwrap(), prefs());
        let custom = UpdatePreferences {
            auto_check: false,
            auto_download: true,
            auto_install: false,
            channel: ReleaseChannel::Prerelease,
        };
        save_preferences_to(&path, &custom).unwrap();
        assert_eq!(load_preferences_from(&path).unwrap(), custom);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"autoCheck\": false"));
        assert!(text.contains("\"channel\": \"prerelease\""));
        assert!(
            fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .all(|entry| !entry.file_name().to_string_lossy().ends_with(".part"))
        );
        let err = parse_preferences(r#"{"channel":"nightly"}"#).unwrap_err();
        assert!(err.contains("invalid update settings"));
        fs::write(&path, r#"{"channel":"invalid"}"#).unwrap();
        assert!(load_preferences_from(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn minisign_signature_validation_rejects_tampering_and_wrong_version() {
        let elf = sample_elf();
        verify_minisign_signature(&elf, TEST_SIG, TEST_PUBKEY, "0.1.3").unwrap();
        let mut tampered = elf.clone();
        tampered[100] = 0x42;
        assert_eq!(
            verify_minisign_signature(&tampered, TEST_SIG, TEST_PUBKEY, "0.1.3")
                .unwrap_err()
                .code(),
            "signature_invalid"
        );
        assert_eq!(
            verify_minisign_signature(&elf, TEST_SIG, TEST_PUBKEY, "0.1.4")
                .unwrap_err()
                .code(),
            "signature_invalid"
        );
        assert_eq!(
            verify_minisign_signature(&elf, TEST_SIG, UPDATER_PUBKEY, "0.1.3")
                .unwrap_err()
                .code(),
            "signature_invalid"
        );
        assert_eq!(
            verify_minisign_signature(&elf, "not-base64!!!", TEST_PUBKEY, "0.1.3")
                .unwrap_err()
                .code(),
            "signature_invalid"
        );
    }

    #[test]
    fn rollback_restores_backup_appimage_atomically() {
        let dir = unique_temp_dir("rollback");
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("LX-Hub-Next.AppImage");
        let old: Vec<u8> = {
            let mut b = sample_elf();
            b[200] = 1;
            b
        };
        let new: Vec<u8> = {
            let mut b = sample_elf();
            b[200] = 2;
            b
        };
        fs::write(&target, &old).unwrap();
        let backup = create_appimage_backup(&target, "0.1.1").unwrap();
        assert!(backup.exists());
        assert_eq!(fs::read(&backup).unwrap(), old);
        fs::write(&target, &new).unwrap();
        let (found, version) = find_rollback_backup(&target).unwrap();
        assert_eq!(found, backup);
        assert_eq!(version, "0.1.1");
        let (_, restored_version) = rollback_appimage(&target).unwrap();
        assert_eq!(restored_version, "0.1.1");
        assert_eq!(fs::read(&target).unwrap(), old);
        assert!(!backup.exists());
        assert!(find_rollback_backup(&target).is_none());
        let deb_status = rollback_for_method("0.1.1", &prefs(), &InstallMethod::Deb);
        assert_eq!(deb_status.phase, "failed");
        assert_eq!(
            deb_status.error_code.as_deref(),
            Some("rollback_unavailable")
        );
        assert!(!deb_status.rollback_available);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_entry_roundtrip_reports_downloaded_status() {
        let dir = unique_temp_dir("cache");
        let elf = sample_elf();
        let meta = CachedUpdateMeta {
            version: "0.1.3".into(),
            notes: Some("notes".into()),
            release_url: Some("https://example.test/release".into()),
            release_name: Some("LX-Hub-Next 0.1.3".into()),
            published_at: None,
            asset_name: "LX-Hub-Next_0.1.3_amd64.AppImage".into(),
            latest_json_url: Some("https://example.test/latest.json".into()),
            sha256: Some(sha256_hex(&elf)),
            signature: Some(TEST_SIG.into()),
        };
        let package = write_cache_entry(&dir, &meta, &elf).unwrap();
        assert!(package.exists());
        assert!(package.starts_with(&dir));
        let (loaded_meta, loaded_path) = read_cached_update_at(&dir, "0.1.1").unwrap();
        assert_eq!(loaded_path, package);
        assert_eq!(loaded_meta.version, "0.1.3");
        assert!(read_cached_update_at(&dir, "0.1.3").is_none());
        let mut status = empty_view(
            "available",
            "0.1.1",
            &InstallMethod::AppImage(PathBuf::from("/tmp/LX-Hub.AppImage")),
            &prefs(),
        );
        apply_cached_status(&mut status, &loaded_meta, elf.len() as u64);
        assert_eq!(status.phase, "downloaded");
        assert_eq!(status.progress.percent, Some(100.0));
        remove_cache_version(&dir, "0.1.3");
        assert!(read_cached_update_at(&dir, "0.1.1").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    fn mock_install_server(
        elf: Vec<u8>,
        sha: String,
        signature: String,
        advertised_asset_size: u64,
    ) -> MockServer {
        let asset_name = "LX-Hub-Next_0.1.3_amd64.AppImage";
        start_mock(move |path, base| match path {
            p if p.starts_with("/repos/Atom-66/LX-Hub-Next/releases") => (
                200,
                vec![("Content-Type".into(), "application/json".into())],
                mock_release_payload(base, asset_name, advertised_asset_size, &sha, &signature),
            ),
            "/manifest" => (
                200,
                vec![],
                manifest_json("0.1.3", asset_name, advertised_asset_size, &sha),
            ),
            "/latest.json" => (
                200,
                vec![],
                latest_json_payload(base, "0.1.3", asset_name, &signature),
            ),
            "/sums" => (200, vec![], format!("{sha}  {asset_name}\n").into_bytes()),
            p if p.starts_with("/asset/") && p.ends_with(".sig") => {
                (200, vec![], signature.clone().into_bytes())
            }
            p if p.starts_with("/asset/") => (200, vec![], elf.clone()),
            _ => (404, vec![], b"{\"message\":\"Not Found\"}".to_vec()),
        })
    }

    #[test]
    fn headless_install_verifies_signature_and_creates_backup() {
        let dir = unique_temp_dir("install");
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("LX-Hub-Next.AppImage");
        let old = {
            let mut b = sample_elf();
            b[300] = 9;
            b
        };
        let new = sample_elf();
        fs::write(&target, &old).unwrap();
        let sha = sha256_hex(&new);
        let server = mock_install_server(new.clone(), sha, TEST_SIG.into(), new.len() as u64);
        let client = build_client("0.1.1", DOWNLOAD_TIMEOUT).unwrap();
        let status = tauri::async_runtime::block_on(install_update_with(
            &client,
            "0.1.1",
            &prefs(),
            &InstallMethod::AppImage(target.clone()),
            &server.base,
            TEST_PUBKEY,
        ));
        assert_eq!(
            status.phase, "installed_restart_required",
            "{:?}",
            status.error_detail
        );
        assert!(status.can_restart);
        assert!(status.rollback_available);
        assert_eq!(status.rollback_version.as_deref(), Some("0.1.1"));
        assert_eq!(fs::read(&target).unwrap(), new);
        let backup = backup_path_for(&target, "0.1.1");
        assert_eq!(fs::read(&backup).unwrap(), old);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_signature_is_rejected_and_leaves_old_appimage_intact() {
        let dir = unique_temp_dir("badsig");
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("LX-Hub-Next.AppImage");
        let old = sample_elf();
        let new = {
            let mut b = sample_elf();
            b[400] = 1;
            b
        };
        fs::write(&target, &old).unwrap();
        let sha = sha256_hex(&new);
        let mut bad_sig = TEST_SIG.to_string();
        bad_sig.pop();
        bad_sig.push('A');
        let server = mock_install_server(new.clone(), sha, bad_sig, new.len() as u64);
        let client = build_client("0.1.1", DOWNLOAD_TIMEOUT).unwrap();
        let status = tauri::async_runtime::block_on(install_update_with(
            &client,
            "0.1.1",
            &prefs(),
            &InstallMethod::AppImage(target.clone()),
            &server.base,
            TEST_PUBKEY,
        ));
        assert_eq!(status.phase, "failed");
        assert_eq!(status.error_code.as_deref(), Some("signature_invalid"));
        assert_eq!(fs::read(&target).unwrap(), old);
        assert!(!backup_path_for(&target, "0.1.1").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn headless_download_stages_next_to_target_for_atomic_rename() {
        let elf = sample_elf();
        let sha = sha256_hex(&elf);
        let payload = elf.clone();
        let server = start_mock(move |path, _| {
            if path == "/asset/LX-Hub-Next_0.8.1_amd64.AppImage" {
                (200, vec![], payload.clone())
            } else {
                (404, vec![], vec![])
            }
        });
        let client = build_client("0.8.0", DOWNLOAD_TIMEOUT).unwrap();
        let asset = SelectedAsset {
            name: "LX-Hub-Next_0.8.1_amd64.AppImage".into(),
            url: format!("{}/asset/LX-Hub-Next_0.8.1_amd64.AppImage", server.base),
            size: Some(elf.len() as u64),
            sha256: Some(sha),
        };
        let staging = unique_temp_dir("staging");
        fs::create_dir_all(&staging).unwrap();
        let temp =
            tauri::async_runtime::block_on(download_asset_to_temp(&client, &asset, &staging))
                .expect("download staged");
        assert_eq!(temp.parent(), Some(staging.as_path()));
        assert_ne!(temp.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            temp.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with(".part")
        );
        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn bad_checksum_and_interrupted_download_leave_old_appimage_intact() {
        let dir = unique_temp_dir("badsha");
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("LX-Hub-Next.AppImage");
        let old = sample_elf();
        let new = {
            let mut b = sample_elf();
            b[400] = 2;
            b
        };
        fs::write(&target, &old).unwrap();
        let bad_sha = "0".repeat(64);
        let server = mock_install_server(new.clone(), bad_sha, TEST_SIG.into(), new.len() as u64);
        let client = build_client("0.1.1", DOWNLOAD_TIMEOUT).unwrap();
        let status = tauri::async_runtime::block_on(install_update_with(
            &client,
            "0.1.1",
            &prefs(),
            &InstallMethod::AppImage(target.clone()),
            &server.base,
            TEST_PUBKEY,
        ));
        assert_eq!(status.phase, "failed");
        assert_eq!(status.error_code.as_deref(), Some("download_failed"));
        assert_eq!(fs::read(&target).unwrap(), old);

        // Server advertises a larger asset than it serves: interrupted/tampered download.
        let sha = sha256_hex(&new);
        let truncated =
            mock_install_server(new.clone(), sha, TEST_SIG.into(), (new.len() + 1024) as u64);
        let status = tauri::async_runtime::block_on(install_update_with(
            &client,
            "0.1.1",
            &prefs(),
            &InstallMethod::AppImage(target.clone()),
            &truncated.base,
            TEST_PUBKEY,
        ));
        assert_eq!(status.phase, "failed");
        assert_eq!(status.error_code.as_deref(), Some("download_failed"));
        assert_eq!(fs::read(&target).unwrap(), old);
        assert!(!backup_path_for(&target, "0.1.1").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_manager_methods_report_commands_and_native_packages_self_install() {
        let client = build_client("0.1.1", DOWNLOAD_TIMEOUT).unwrap();
        // AUR/source/dev builds never self-install; they report the command
        // immediately with an install_failed status.
        for (method, needle) in [
            (InstallMethod::Aur, "yay -S"),
            (InstallMethod::SourceInstaller, "install.sh"),
            (InstallMethod::DevBuild, "cargo build"),
        ] {
            let status = tauri::async_runtime::block_on(install_update_with(
                &client,
                "0.1.1",
                &prefs(),
                &method,
                "http://127.0.0.1:9",
                TEST_PUBKEY,
            ));
            assert_eq!(status.phase, "failed", "{method:?}");
            assert_eq!(status.error_code.as_deref(), Some("install_failed"));
            assert!(!status.can_install);
            assert!(
                status
                    .update_command
                    .as_deref()
                    .unwrap_or_default()
                    .contains(needle),
                "{method:?}: {:?}",
                status.update_command
            );
        }
        // Official native packages installed by the curl installer now
        // self-update: they attempt the network fetch and keep the manual
        // package-manager command visible as a fallback.
        for (method, needle) in [
            (InstallMethod::Arch, "pacman -U"),
            (InstallMethod::Deb, "apt install"),
            (InstallMethod::Rpm, "dnf install"),
        ] {
            let status = tauri::async_runtime::block_on(install_update_with(
                &client,
                "0.1.1",
                &prefs(),
                &method,
                "http://127.0.0.1:9",
                TEST_PUBKEY,
            ));
            assert_eq!(status.phase, "failed", "{method:?}");
            assert_ne!(status.error_code.as_deref(), Some("install_failed"));
            assert!(
                status
                    .update_command
                    .as_deref()
                    .unwrap_or_default()
                    .contains(needle),
                "{method:?}: {:?}",
                status.update_command
            );
        }
    }

    #[test]
    fn package_install_invocation_builds_pkexec_commands() {
        let pkg = Path::new("/cache/lx-hub-next-0.1.3-1-x86_64.pkg.tar.zst");
        let (program, args) = package_install_invocation(&InstallMethod::Arch, pkg).unwrap();
        assert_eq!(program, "pkexec");
        assert_eq!(
            args,
            vec![
                "pacman".to_string(),
                "-U".to_string(),
                "--noconfirm".to_string(),
                pkg.to_string_lossy().to_string(),
            ]
        );
        let (_, deb_args) =
            package_install_invocation(&InstallMethod::Deb, Path::new("/tmp/x.deb")).unwrap();
        assert_eq!(deb_args[0], "apt-get");
        assert_eq!(deb_args[1], "install");
        let (_, rpm_args) =
            package_install_invocation(&InstallMethod::Rpm, Path::new("/tmp/x.rpm")).unwrap();
        assert_eq!(rpm_args[0], "dnf");
        assert!(package_install_invocation(&InstallMethod::Aur, pkg).is_err());
        assert!(package_install_invocation(&InstallMethod::Unknown, pkg).is_err());
    }

    #[test]
    fn run_package_installer_reports_success_and_auth_failure() {
        let dir = unique_temp_dir("pkg-runner");
        fs::create_dir_all(&dir).unwrap();
        let ok_script = dir.join("ok.sh");
        fs::write(&ok_script, "#!/bin/sh\nexit 0\n").unwrap();
        let fail_script = dir.join("deny.sh");
        fs::write(
            &fail_script,
            "#!/bin/sh\necho 'Error executing command as another user' >&2\nexit 126\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&ok_script, fs::Permissions::from_mode(0o755)).unwrap();
            fs::set_permissions(&fail_script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        run_package_installer(&ok_script.to_string_lossy(), &[]).unwrap();
        let err = run_package_installer(&fail_script.to_string_lossy(), &[]).unwrap_err();
        assert_eq!(err.code(), "install_failed");
        assert!(err.detail().contains("authorization cancelled"));
        assert!(err.detail().contains("exited with"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn asset_magic_validates_native_package_formats() {
        assert!(AssetMagic::for_method(&InstallMethod::Arch).matches(&[0x28, 0xb5, 0x2f, 0xfd, 0]));
        assert!(AssetMagic::for_method(&InstallMethod::Deb).matches(b"!<arch>\nrest"));
        assert!(AssetMagic::for_method(&InstallMethod::Rpm).matches(&[0xed, 0xab, 0xee, 0xdb, 0]));
        assert!(!AssetMagic::for_method(&InstallMethod::Arch).matches(b"!<arch>\n"));
        assert!(!AssetMagic::for_method(&InstallMethod::Deb).matches(b"\x7fELF"));
        assert!(!AssetMagic::for_method(&InstallMethod::Rpm).matches(b"PK\x03\x04"));
    }

    #[test]
    fn native_arch_check_reports_installable_package() {
        let pkg: Vec<u8> = {
            let mut bytes = vec![0u8; 4096];
            bytes[..4].copy_from_slice(&[0x28, 0xb5, 0x2f, 0xfd]);
            bytes
        };
        let sha = sha256_hex(&pkg);
        let pkg_for_server = pkg.clone();
        let sha_for_server = sha.clone();
        let asset_name = "lx-hub-next-0.1.3-1-x86_64.pkg.tar.zst";
        let server = start_mock(move |path, base| match path {
            p if p.starts_with("/repos/Atom-66/LX-Hub-Next/releases") => (
                200,
                vec![("Content-Type".into(), "application/json".into())],
                serde_json::to_vec(&serde_json::json!([{
                    "tag_name": "v0.1.3",
                    "name": "LX-Hub-Next 0.1.3",
                    "body": "- Arch package update",
                    "html_url": "https://github.com/Atom-66/LX-Hub-Next/releases/tag/v0.1.3",
                    "draft": false,
                    "prerelease": false,
                    "assets": [
                        {
                            "name": asset_name,
                            "size": pkg_for_server.len(),
                            "url": format!("{base}/asset/{asset_name}"),
                            "browser_download_url": format!("{base}/asset/{asset_name}")
                        },
                        {
                            "name": "update-manifest.json",
                            "size": 400,
                            "url": format!("{base}/manifest"),
                            "browser_download_url": format!("{base}/manifest")
                        },
                        {
                            "name": "SHA256SUMS.txt",
                            "size": 100,
                            "url": format!("{base}/sums"),
                            "browser_download_url": format!("{base}/sums")
                        }
                    ]
                }]))
                .unwrap(),
            ),
            "/manifest" => (
                200,
                vec![],
                serde_json::to_vec(&serde_json::json!({
                    "version": "0.1.3",
                    "tag": "v0.1.3",
                    "notes": "Arch package update",
                    "artifacts": [{
                        "filename": asset_name,
                        "os": "linux",
                        "arch": "x86_64",
                        "variant": "linux_arch",
                        "sha256": sha_for_server,
                        "size": pkg_for_server.len()
                    }]
                }))
                .unwrap(),
            ),
            "/sums" => (
                200,
                vec![],
                format!("{sha_for_server}  {asset_name}\n").into_bytes(),
            ),
            "/bad/not-zstd" => (200, vec![], b"not-zstd".to_vec()),
            p if p.starts_with("/asset/") => (200, vec![], pkg_for_server.clone()),
            _ => (404, vec![], b"{\"message\":\"Not Found\"}".to_vec()),
        });
        let client = build_client("0.1.1", CHECK_TIMEOUT).unwrap();
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &server.base,
            &InstallMethod::Arch,
            &prefs(),
        ));
        assert_eq!(view.phase, "available", "{:?}", view.error_detail);
        assert_eq!(view.latest_version.as_deref(), Some("0.1.3"));
        assert!(view.can_install);
        assert_eq!(view.asset_name.as_deref(), Some(asset_name));
        assert!(
            view.update_command
                .as_deref()
                .unwrap_or_default()
                .contains("pacman -U")
        );

        // Download helper verifies SHA-256 and package magic.
        let dir = unique_temp_dir("arch-download");
        fs::create_dir_all(&dir).unwrap();
        let asset = SelectedAsset {
            name: asset_name.into(),
            url: format!("{}/asset/{asset_name}", server.base),
            size: Some(pkg.len() as u64),
            sha256: Some(sha.clone()),
        };
        let path = tauri::async_runtime::block_on(download_package_to_temp(
            &client,
            &asset,
            &dir,
            &InstallMethod::Arch,
        ))
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), pkg);
        let _ = fs::remove_file(&path);
        let mut bad = asset.clone();
        bad.sha256 = Some("0".repeat(64));
        let err = tauri::async_runtime::block_on(download_package_to_temp(
            &client,
            &bad,
            &dir,
            &InstallMethod::Arch,
        ))
        .unwrap_err();
        assert_eq!(err.code(), "download_failed");
        let mut wrong_magic = asset.clone();
        wrong_magic.name = "wrong.pkg.tar.zst".into();
        wrong_magic.sha256 = Some(sha256_hex(b"not-zstd"));
        let wrong_asset = SelectedAsset {
            name: wrong_magic.name.clone(),
            url: format!("{}/bad/not-zstd", server.base),
            size: Some(8),
            sha256: wrong_magic.sha256.clone(),
        };
        let err = tauri::async_runtime::block_on(download_package_to_temp(
            &client,
            &wrong_asset,
            &dir,
            &InstallMethod::Arch,
        ))
        .unwrap_err();
        assert_eq!(err.code(), "download_failed");
        assert!(
            err.detail().contains("not a valid Arch package"),
            "{}",
            err.detail()
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
