//! Manual update check, artifact selection and safe AppImage self-update
//! against the public GitHub Releases API.
//!
//! Network access only happens when the frontend explicitly invokes a
//! command; failures are reported with a precise, non-secret error code and a
//! sanitized diagnostic detail, never as a generic connection message.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
    DownloadFailed(String),
    InstallFailed(String),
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
            Self::DownloadFailed(_) => "download_failed",
            Self::InstallFailed(_) => "install_failed",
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
            | Self::DownloadFailed(d)
            | Self::InstallFailed(d) => d,
        }
    }

    fn log_label(&self) -> &'static str {
        self.code()
    }
}

/// Result shown inline by the About/Settings update checker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckView {
    /// `available`, `up_to_date`, `failed`, or `installed_restart_required`.
    pub status: String,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub error_code: Option<String>,
    pub error_detail: Option<String>,
    pub install_method: String,
    pub can_install: bool,
    pub update_command: Option<String>,
    pub asset_name: Option<String>,
    pub can_restart: bool,
}

/// How this copy of LX-Hub was installed; drives artifact selection and the
/// update instructions shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallMethod {
    AppImage(PathBuf),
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
            Self::Deb => Some("linux_deb"),
            Self::Rpm => Some("linux_rpm"),
            Self::SourceInstaller | Self::DevBuild => Some("source"),
            Self::Aur | Self::Unknown => None,
        }
    }

    fn can_self_install(&self) -> bool {
        matches!(self, Self::AppImage(_))
    }
}

#[derive(Debug, Deserialize)]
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

fn empty_view(current: &str, method: &InstallMethod) -> UpdateCheckView {
    UpdateCheckView {
        status: "failed".into(),
        current_version: current.into(),
        latest_version: None,
        release_url: None,
        release_name: None,
        release_notes: None,
        published_at: None,
        error_code: None,
        error_detail: None,
        install_method: method.label().into(),
        can_install: false,
        update_command: update_command_for(method, None),
        asset_name: None,
        can_restart: false,
    }
}

fn failed_view(current: &str, method: &InstallMethod, error: &UpdateError) -> UpdateCheckView {
    let mut view = empty_view(current, method);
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
/// prereleases are ignored for stable installations and considered when the
/// installed version itself is a prerelease.
fn select_release(
    current: &semver::Version,
    releases: Vec<Release>,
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

    let allow_prerelease = is_prerelease(current);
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
    match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => other,
    }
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
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("lxhub") || name.starts_with("lx-hub") {
                    return InstallMethod::Aur;
                }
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

/// Core check implementation with explicit client, version, repository, API
/// base and install method so unit and live tests exercise the real path.
async fn check_with(
    client: &reqwest::Client,
    current: &str,
    repo_url: &str,
    api_base: &str,
    method: &InstallMethod,
) -> UpdateCheckView {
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
            return failed_view(current, method, &error);
        }
    };
    let result: Result<UpdateCheckView, UpdateError> = async {
        let releases = fetch_releases(client, repo_url, api_base).await?;
        let selected = select_release(&current_version, releases)?;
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
            let mut view = empty_view(current, method);
            view.status = "up_to_date".into();
            view.latest_version = Some(latest);
            view.release_url = release_url;
            view.release_name = release_name;
            view.release_notes = notes;
            view.published_at = published_at;
            log_update(&format!(
                "{repo_url}: up to date (current {current}, latest {})",
                view.latest_version.as_deref().unwrap_or("-")
            ));
            return Ok(view);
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
        let can_install = method.can_self_install()
            && asset
                .as_ref()
                .and_then(|asset| asset.sha256.as_ref())
                .is_some();
        let mut view = empty_view(current, method);
        view.status = "available".into();
        view.latest_version = Some(latest.clone());
        view.release_url = release_url;
        view.release_name = release_name;
        view.release_notes = notes.or_else(|| manifest.and_then(|m| m.notes));
        view.published_at = published_at;
        view.can_install = can_install;
        view.update_command = update_command;
        view.asset_name = asset_name.clone();
        log_update(&format!(
            "{repo_url}: update available {current} -> {latest} ({} / {}, asset {})",
            method.label(),
            current_arch(),
            asset_name.as_deref().unwrap_or("package-manager")
        ));
        Ok(view)
    }
    .await;

    match result {
        Ok(view) => view,
        Err(error) => {
            log_update(&format!(
                "check failed [{}]: {}",
                error.log_label(),
                error.detail()
            ));
            failed_view(current, method, &error)
        }
    }
}

/// Fetches the latest published release on demand. Never called at startup.
pub async fn check_for_updates() -> UpdateCheckView {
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
            return failed_view(current, &method, &error);
        }
    };
    check_with(&client, current, lxhub_core::REPO_URL, &api_base(), &method).await
}

// ---------------------------------------------------------------------------
// Safe AppImage download and replacement
// ---------------------------------------------------------------------------

#[cfg(test)]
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

/// Re-checks the release on the server, verifies the downloaded artifact and
/// atomically replaces the running AppImage. Configuration, profiles and all
/// user data live outside the AppImage and are never touched.
pub async fn install_update() -> UpdateCheckView {
    let current = env!("CARGO_PKG_VERSION");
    let method = detect_install_method();
    let InstallMethod::AppImage(target) = &method else {
        let error = UpdateError::InstallFailed(format!(
            "automatic installation is not available for '{}' installations; use the package manager or release page",
            method.label()
        ));
        log_update(&format!(
            "install failed [{}]: {}",
            error.log_label(),
            error.detail()
        ));
        let mut view = failed_view(current, &method, &error);
        view.update_command = update_command_for(&method, None);
        return view;
    };
    let client = match build_client(current, DOWNLOAD_TIMEOUT) {
        Ok(client) => client,
        Err(error) => return failed_view(current, &method, &error),
    };
    let base = api_base();
    let result: Result<UpdateCheckView, UpdateError> = async {
        let releases = fetch_releases(&client, lxhub_core::REPO_URL, &base).await?;
        let current_version = semver::Version::parse(current).map_err(|err| {
            UpdateError::InvalidResponse(format!("installed version is not SemVer: {err}"))
        })?;
        let selected = select_release(&current_version, releases)?;
        if selected.version.cmp(&current_version) != Ordering::Greater {
            let mut view = empty_view(current, &method);
            view.status = "up_to_date".into();
            view.latest_version = Some(selected.version.to_string());
            view.release_url = (!selected.release.html_url.trim().is_empty())
                .then(|| selected.release.html_url.clone());
            return Ok(view);
        }
        let latest = selected.version.to_string();
        let release = selected.release;
        let manifest = fetch_manifest(&client, &release).await?;
        if let Some(manifest) = manifest.as_ref()
            && manifest.version != latest
        {
            return Err(UpdateError::InvalidResponse(format!(
                "update manifest version {} does not match release {latest}",
                manifest.version
            )));
        }
        let asset = resolve_asset(
            &client,
            &method,
            current_arch(),
            &release,
            manifest.as_ref(),
        )
        .await?;
        download_and_replace_appimage(&client, &asset, target).await?;
        let mut view = empty_view(current, &method);
        view.status = "installed_restart_required".into();
        view.latest_version = Some(latest);
        view.release_url = (!release.html_url.trim().is_empty()).then(|| release.html_url.clone());
        view.release_name = release
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        view.release_notes = truncate_notes(release.body.as_deref().unwrap_or(""));
        view.asset_name = Some(asset.name);
        view.can_restart = true;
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
            failed_view(current, &method, &error)
        }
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
        let selected = select_release(&current, releases).unwrap();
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
        let selected = select_release(&current, releases).unwrap();
        assert_eq!(selected.version.to_string(), "0.2.0");
    }

    #[test]
    fn prerelease_installs_can_see_newer_prereleases() {
        let current = parse_tag_version("0.2.0-rc.1").unwrap();
        let releases = vec![
            release("v0.2.0-rc.2", true, false),
            release("v0.1.9", false, false),
        ];
        let selected = select_release(&current, releases).unwrap();
        assert_eq!(selected.version.to_string(), "0.2.0-rc.2");
    }

    #[test]
    fn no_published_releases_is_its_own_error() {
        let current = parse_tag_version("0.1.1").unwrap();
        let err = select_release(&current, vec![]).unwrap_err();
        assert_eq!(err.code(), "no_releases");
        let err = select_release(&current, vec![release("v2.0.0-rc.1", true, false)]).unwrap_err();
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
        assert_eq!(InstallMethod::Deb.asset_variant(), Some("linux_deb"));
        assert_eq!(InstallMethod::Rpm.asset_variant(), Some("linux_rpm"));
        assert_eq!(InstallMethod::Aur.asset_variant(), None);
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

    fn mock_release_payload(base: &str, asset_name: &str, asset_size: u64) -> Vec<u8> {
        let manifest = manifest_json("0.1.3", asset_name, asset_size, &"0".repeat(64));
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
        ));
        assert_eq!(check.status, "available");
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
        ));
        assert_eq!(up_to_date.status, "up_to_date");

        // Deb install gets the deb asset and a package manager command.
        let deb_client = build_client("0.1.1", CHECK_TIMEOUT).unwrap();
        let deb_view = tauri::async_runtime::block_on(check_with(
            &deb_client,
            "0.1.1",
            REPO,
            &server.base,
            &InstallMethod::Deb,
        ));
        assert_eq!(deb_view.status, "failed");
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
            ));
            assert_eq!(view.status, "available", "{method:?}");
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
        ));
        assert_eq!(unknown.status, "available");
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
            let selected =
                select_release(&semver::Version::parse("0.1.1").unwrap(), releases).unwrap();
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
        ));
        assert_eq!(view.status, "failed");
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
        ));
        assert_eq!(view.error_code.as_deref(), Some("rate_limited"));

        let not_found = start_mock(|_, _| (404, vec![], b"{\"message\":\"Not Found\"}".to_vec()));
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &not_found.base,
            &InstallMethod::Deb,
        ));
        assert_eq!(view.error_code.as_deref(), Some("invalid_repository"));

        let invalid = start_mock(|_, _| (200, vec![], b"<html>oops</html>".to_vec()));
        let view = tauri::async_runtime::block_on(check_with(
            &client,
            "0.1.1",
            REPO,
            &invalid.base,
            &InstallMethod::Deb,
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
        ));
        assert_eq!(view.status, "failed");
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
        ));
        println!(
            "live update check: {}",
            serde_json::to_string_pretty(&view).unwrap()
        );
        assert_ne!(view.status, "failed", "{:?}", view.error_detail);
    }
}
