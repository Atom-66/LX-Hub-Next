//! Lightweight manual update check against the GitHub Releases API.
//!
//! Network access only happens when the frontend explicitly invokes the
//! command; failures are reported as a quiet failed status, never as an error.

use std::time::Duration;

use serde::{Deserialize, Serialize};

const CHECK_TIMEOUT: Duration = Duration::from_secs(6);

/// Result shown inline by the About/Settings update checker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckView {
    /// `available`, `up_to_date`, or `failed`.
    pub status: String,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LatestRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    html_url: String,
}

fn failed(current: &str) -> UpdateCheckView {
    UpdateCheckView {
        status: "failed".into(),
        current_version: current.into(),
        latest_version: None,
        release_url: None,
    }
}

/// Builds the GitHub latest-release API URL from the canonical repository URL.
pub fn release_api_url(repo_url: &str) -> String {
    let path = repo_url
        .trim_end_matches('/')
        .strip_prefix("https://github.com/")
        .unwrap_or(repo_url)
        .trim_matches('/');
    format!("https://api.github.com/repos/{path}/releases/latest")
}

/// Evaluates a GitHub latest-release JSON payload without performing I/O.
pub fn evaluate_release(current: &str, payload: &str) -> UpdateCheckView {
    let Ok(release) = serde_json::from_str::<LatestRelease>(payload) else {
        return failed(current);
    };
    let Some(latest) = normalize_version(&release.tag_name) else {
        return failed(current);
    };
    let Some(current_parts) = parse_version(current) else {
        return failed(current);
    };
    let latest_parts = parse_version(&latest).unwrap_or_default();
    let is_newer = compare_versions(&latest_parts, &current_parts).is_gt();
    UpdateCheckView {
        status: if is_newer { "available" } else { "up_to_date" }.into(),
        current_version: current.into(),
        latest_version: Some(latest),
        release_url: if release.html_url.trim().is_empty() {
            None
        } else {
            Some(release.html_url)
        },
    }
}

fn normalize_version(tag: &str) -> Option<String> {
    let trimmed = tag.trim();
    let version = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if parse_version(version).is_none() {
        return None;
    }
    Some(version.to_string())
}

fn parse_version(value: &str) -> Option<Vec<u64>> {
    let core = value.trim().split(['-', '+']).next().unwrap_or_default();
    if core.is_empty() {
        return None;
    }
    let parts = core
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

fn compare_versions(left: &[u64], right: &[u64]) -> std::cmp::Ordering {
    let len = left.len().max(right.len());
    for index in 0..len {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        match a.cmp(&b) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    std::cmp::Ordering::Equal
}

/// Fetches the latest release on demand. Never called during app startup.
pub async fn check_for_updates() -> UpdateCheckView {
    let current = env!("CARGO_PKG_VERSION");
    let url = release_api_url(lxhub_core::REPO_URL);
    let client = match reqwest::Client::builder()
        .timeout(CHECK_TIMEOUT)
        .user_agent(format!("{}/{}", lxhub_core::APP_SLUG, current))
        .build()
    {
        Ok(client) => client,
        Err(_) => return failed(current),
    };
    let response = match client.get(url).send().await {
        Ok(response) if response.status().is_success() => response,
        _ => return failed(current),
    };
    match response.text().await {
        Ok(body) => evaluate_release(current, &body),
        Err(_) => failed(current),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_url_uses_repository_slug() {
        assert_eq!(
            release_api_url("https://github.com/Atom-66/LX-Hub-Next/"),
            "https://api.github.com/repos/Atom-66/LX-Hub-Next/releases/latest"
        );
    }

    #[test]
    fn newer_tag_reports_available() {
        let payload = r#"{"tag_name":"v9.1.0","html_url":"https://example.test/release"}"#;
        let result = evaluate_release("0.1.0", payload);
        assert_eq!(result.status, "available");
        assert_eq!(result.latest_version.as_deref(), Some("9.1.0"));
        assert_eq!(result.release_url.as_deref(), Some("https://example.test/release"));
    }

    #[test]
    fn same_or_older_tag_is_up_to_date() {
        let payload = r#"{"tag_name":"v0.1.0","html_url":"https://example.test/release"}"#;
        assert_eq!(evaluate_release("0.1.0", payload).status, "up_to_date");
        let older = r#"{"tag_name":"0.0.9","html_url":"https://example.test/release"}"#;
        assert_eq!(evaluate_release("0.1.0", older).status, "up_to_date");
    }

    #[test]
    fn malformed_payload_fails_quietly() {
        let result = evaluate_release("0.1.0", "not json");
        assert_eq!(result.status, "failed");
        assert!(result.latest_version.is_none());
        assert!(result.release_url.is_none());
    }
}
