// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Self-update discovery and download verification for fcode.
//!
//! Checks the repository's "latest release" endpoint (GitHub-compatible by
//! default), caches the result under the daemon data directory, and can fetch
//! the platform asset with SHA256 verification. Every network path is
//! best-effort: timeouts, 404s and offline errors surface as a clean
//! `unavailable` status, never as a hard failure.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::Query,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::schedule::data_dir;
use crate::state::DaemonState;
use fcode_provider::config_store::load_settings;

/// Cached update checks stay valid for 12 hours.
const CACHE_MAX_AGE_SECS: i64 = 43_200;

/// Hard timeout for every update-related HTTP request.
const HTTP_TIMEOUT_SECS: u64 = 4;

/// Release-notes summaries are truncated to this many characters.
const NOTES_MAX_CHARS: usize = 400;

/// Where a release check came out one of these four ways.
const STATUS_DISABLED: &str = "disabled";
const STATUS_UP_TO_DATE: &str = "up_to_date";
const STATUS_UPDATE_AVAILABLE: &str = "update_available";
const STATUS_UNAVAILABLE: &str = "unavailable";

/// Effective update-check configuration.
#[derive(Debug, Clone)]
pub struct UpdateConfig {
    /// `owner/repo` to query for the latest release.
    pub repo: String,
    /// API base URL, without a trailing slash.
    pub api_base: String,
    /// True when checks are suppressed by environment or user settings.
    pub disabled: bool,
    /// JSON cache file for the last completed check.
    pub cache_path: PathBuf,
    /// Version string of the running binary.
    pub current_version: String,
}

impl UpdateConfig {
    /// Build the effective configuration from environment variables, user
    /// settings and the data directory.
    #[must_use]
    pub fn load() -> Self {
        let repo = std::env::var("FCODE_UPDATE_REPO")
            .unwrap_or_else(|_| "ftooling/fcode".to_string())
            .trim()
            .to_string();
        let api_base = std::env::var("FCODE_UPDATE_API_URL")
            .unwrap_or_else(|_| "https://api.github.com".to_string())
            .trim()
            .trim_end_matches('/')
            .to_string();
        let env_disabled = std::env::var("FCODE_NO_UPDATE_CHECK").is_ok_and(|v| v.trim() == "1");
        let settings_disabled = !load_settings()
            .map(|s| s.update_check_enabled)
            .unwrap_or(true);
        Self {
            repo,
            api_base,
            disabled: env_disabled || settings_disabled,
            cache_path: data_dir().join("update-check.json"),
            current_version: fcode_protocol::PROTOCOL_VERSION.to_string(),
        }
    }
}

/// Outcome of an update check, also the on-disk cache format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    /// One of `disabled`, `up_to_date`, `update_available`, `unavailable`.
    pub status: String,
    /// Version of the running binary at check time.
    pub current_version: String,
    /// Latest published version tag, when known.
    pub latest_version: Option<String>,
    /// True only when `status == "update_available"`.
    pub update_available: bool,
    /// Human-facing release page URL.
    pub release_url: Option<String>,
    /// Truncated plain-text release-notes summary (kept for older clients).
    pub notes_summary: Option<String>,
    /// Full release notes body in Markdown for the in-app renderer.
    pub notes: Option<String>,
    /// Asset file name selected for the current platform.
    pub asset_name: Option<String>,
    /// Direct download URL for the platform asset.
    pub asset_url: Option<String>,
    /// URL of a `SHA256SUMS`-style checksum document.
    pub checksum_url: Option<String>,
    /// Unix seconds when the check completed.
    pub checked_at_epoch_secs: i64,
    /// Diagnostic detail; `None` for expected outcomes.
    pub error: Option<String>,
}

fn now_epoch_secs() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn base_result(config: &UpdateConfig, status: &str, error: Option<String>) -> UpdateCheckResult {
    UpdateCheckResult {
        status: status.to_string(),
        current_version: config.current_version.clone(),
        latest_version: None,
        update_available: false,
        release_url: None,
        notes_summary: None,
        notes: None,
        asset_name: None,
        asset_url: None,
        checksum_url: None,
        checked_at_epoch_secs: now_epoch_secs(),
        error,
    }
}

/// Return the cached check result when it is younger than the cache TTL.
#[must_use]
pub fn cached_status(config: &UpdateConfig) -> Option<UpdateCheckResult> {
    let text = std::fs::read_to_string(&config.cache_path).ok()?;
    let cached: UpdateCheckResult = serde_json::from_str(&text).ok()?;
    let age = now_epoch_secs().checked_sub(cached.checked_at_epoch_secs)?;
    if (0..CACHE_MAX_AGE_SECS).contains(&age) {
        Some(cached)
    } else {
        None
    }
}

fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let core = value
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

/// True when `latest` parses as a strictly newer `v?MAJOR.MINOR.PATCH` than
/// `current`. Unparseable inputs never trigger a false update prompt.
#[must_use]
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_version(current), parse_version(latest)) {
        (Some(current), Some(latest)) => latest > current,
        _ => false,
    }
}

fn parse_url_parts(raw: &str) -> Result<(&str, &str, &str), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\')
    {
        return Err(format!("invalid updater url: {raw}"));
    }
    let (scheme, rest) = if let Some(rest) = trimmed.strip_prefix("https://") {
        ("https", rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        ("http", rest)
    } else {
        return Err(format!("unsupported updater url scheme: {raw}"));
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err(format!("invalid updater authority: {raw}"));
    }
    let host = if authority.starts_with('[') {
        match authority.find(']') {
            Some(end) => &authority[..=end],
            None => return Err(format!("invalid IPv6 host in updater url: {raw}")),
        }
    } else {
        authority.split(':').next().unwrap_or(authority)
    };
    if host.is_empty() {
        return Err(format!("empty host in updater url: {raw}"));
    }
    let path = &rest[authority_end..];
    Ok((scheme, host, path))
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]"
}

fn is_github_release_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "api.github.com"
            | "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
            | "codeload.github.com"
    )
}

fn validate_repo_slug(repo: &str) -> Result<(), String> {
    let mut parts = repo.split('/');
    let Some(owner) = parts.next() else {
        return Err("empty update repository".to_string());
    };
    let Some(name) = parts.next() else {
        return Err(format!("invalid update repository slug: {repo}"));
    };
    if parts.next().is_some()
        || owner.is_empty()
        || name.is_empty()
        || [owner, name].iter().any(|seg| {
            *seg == "."
                || *seg == ".."
                || !seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
    {
        return Err(format!("invalid update repository slug: {repo}"));
    }
    Ok(())
}

fn validate_updater_url(config: &UpdateConfig, raw_url: &str) -> Result<(), String> {
    let (scheme, host, _) = parse_url_parts(raw_url)?;
    let (base_scheme, base_host, _) = parse_url_parts(&config.api_base)?;
    if scheme == "http" {
        if base_scheme == "http" && is_loopback_host(base_host) && is_loopback_host(host) {
            return Ok(());
        }
        return Err(format!("refusing plaintext updater url: {raw_url}"));
    }
    if base_host.eq_ignore_ascii_case("api.github.com") {
        if !is_github_release_host(host) {
            return Err(format!("refusing untrusted updater host '{host}'"));
        }
        return Ok(());
    }
    if !host.eq_ignore_ascii_case(base_host) && !is_github_release_host(host) {
        return Err(format!("refusing untrusted updater host '{host}'"));
    }
    Ok(())
}

fn release_url(config: &UpdateConfig) -> Result<String, String> {
    validate_repo_slug(&config.repo)?;
    let url = format!("{}/repos/{}/releases/latest", config.api_base, config.repo);
    validate_updater_url(config, &url)?;
    Ok(url)
}

fn http_client(config: &UpdateConfig) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("fcode/{}", config.current_version))
        .build()
        .map_err(|e| format!("failed to build http client: {e}"))
}

async fn send_validated_get(
    client: &reqwest::Client,
    config: &UpdateConfig,
    url: &str,
) -> Result<reqwest::Response, String> {
    let mut current = url.to_string();
    for _hop in 0..=3 {
        validate_updater_url(config, &current)?;
        let resp = client
            .get(&current)
            .send()
            .await
            .map_err(|e| format!("request to {current} failed: {e}"))?;
        if resp.status().is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| format!("redirect without Location from {current}"))?
                .trim();
            current = if location.starts_with('/') {
                let (scheme, _, _) = parse_url_parts(&current)?;
                let rest = current
                    .strip_prefix(&format!("{scheme}://"))
                    .ok_or("malformed redirect base")?;
                let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
                format!("{scheme}://{authority}{location}")
            } else {
                location.to_string()
            };
            continue;
        }
        if resp.status().as_u16() == 404 {
            return Err(format!("not found: {current}"));
        }
        if !resp.status().is_success() {
            return Err(format!("http {} from {current}", resp.status().as_u16()));
        }
        return Ok(resp);
    }
    Err(format!("too many redirects fetching {url}"))
}

async fn get_text(
    client: &reqwest::Client,
    config: &UpdateConfig,
    url: &str,
) -> Result<String, String> {
    let resp = send_validated_get(client, config, url).await?;
    resp.text()
        .await
        .map_err(|e| format!("failed to read {url}: {e}"))
}

async fn get_bytes(
    client: &reqwest::Client,
    config: &UpdateConfig,
    url: &str,
) -> Result<Vec<u8>, String> {
    let resp = send_validated_get(client, config, url).await?;
    resp.bytes()
        .await
        .map(|b| b.to_vec())
        .map_err(|e| format!("failed to read {url}: {e}"))
}

fn asset_matches_platform(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if cfg!(target_os = "windows") {
        lower.contains("-windows-x86_64") || lower.ends_with(".exe")
    } else if cfg!(target_os = "macos") {
        lower.contains("-macos-") || lower.contains("-darwin-")
    } else {
        lower.contains("-linux-")
    }
}

fn asset_is_checksums(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "sha256sums" || lower == "sha256sums.txt" || lower.ends_with(".sha256")
}

fn summarize_notes(body: &str) -> Option<String> {
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() <= NOTES_MAX_CHARS {
        return Some(collapsed);
    }
    let mut summary: String = collapsed.chars().take(NOTES_MAX_CHARS - 1).collect();
    summary.push('…');
    Some(summary)
}

fn result_from_release(config: &UpdateConfig, body: &Value) -> UpdateCheckResult {
    let latest_version = body
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let update_available = latest_version
        .as_deref()
        .is_some_and(|latest| is_newer_version(&config.current_version, latest));

    let mut asset_name: Option<String> = None;
    let mut asset_url: Option<String> = None;
    let mut checksum_url: Option<String> = None;
    if let Some(assets) = body.get("assets").and_then(Value::as_array) {
        for asset in assets {
            let name = asset
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let url = asset
                .get("browser_download_url")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if name.is_empty() || url.is_empty() {
                continue;
            }
            if asset_name.is_none() && asset_matches_platform(name) {
                asset_name = Some(name.to_string());
                asset_url = Some(url.to_string());
            }
            if checksum_url.is_none() && asset_is_checksums(name) {
                checksum_url = Some(url.to_string());
            }
        }
    }

    let notes_text = body.get("body").and_then(Value::as_str);
    let notes_summary = notes_text.and_then(summarize_notes);
    let notes = notes_text.map(|raw| {
        let cleaned = raw.replace('\u{feff}', "");
        if cleaned.chars().count() > 16_000 {
            cleaned.chars().take(16_000).collect()
        } else {
            cleaned
        }
    });
    let release_url = body
        .get("html_url")
        .and_then(Value::as_str)
        .map(str::to_string);

    let status = if update_available {
        STATUS_UPDATE_AVAILABLE
    } else {
        STATUS_UP_TO_DATE
    };
    UpdateCheckResult {
        status: status.to_string(),
        current_version: config.current_version.clone(),
        latest_version,
        update_available,
        release_url,
        notes_summary,
        notes,
        asset_name,
        asset_url,
        checksum_url,
        checked_at_epoch_secs: now_epoch_secs(),
        error: None,
    }
}

/// Write the cache atomically: serialize to a sibling temp file, then rename.
fn write_cache(config: &UpdateConfig, result: &UpdateCheckResult) {
    if config.cache_path.file_name().is_none() {
        return;
    }
    let Ok(text) = serde_json::to_string_pretty(result) else {
        return;
    };
    if let Some(parent) = config.cache_path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let tmp = config.cache_path.with_extension("json.tmp");
    if std::fs::write(&tmp, &text).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    if std::fs::rename(&tmp, &config.cache_path).is_err() {
        // Windows `rename` refuses to clobber an existing file; retry once
        // after removing the previous cache entry.
        let replaced = std::fs::remove_file(&config.cache_path)
            .and_then(|()| std::fs::rename(&tmp, &config.cache_path));
        if replaced.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// Check for a newer release. Disabled configs make zero HTTP requests;
/// fresh cache hits are returned unless `force_refresh` is set. Timeouts,
/// 404s and offline errors yield a clean `unavailable` result and are logged
/// at debug level only.
pub async fn check_updates(config: &UpdateConfig, force_refresh: bool) -> UpdateCheckResult {
    if config.disabled {
        return base_result(config, STATUS_DISABLED, None);
    }
    if !force_refresh && let Some(cached) = cached_status(config) {
        return cached;
    }
    let outcome: Result<UpdateCheckResult, String> = async {
        let url = release_url(config)?;
        let client = http_client(config)?;
        let text = get_text(&client, config, &url).await?;
        let body: Value =
            serde_json::from_str(&text).map_err(|e| format!("invalid release json: {e}"))?;
        Ok(result_from_release(config, &body))
    }
    .await;
    match outcome {
        Ok(result) => {
            let cache_config = config.clone();
            let cache_result = result.clone();
            let _ = tokio::task::spawn_blocking(move || write_cache(&cache_config, &cache_result))
                .await;
            result
        }
        Err(e) => {
            tracing::debug!("update check failed, reporting unavailable: {e}");
            base_result(config, STATUS_UNAVAILABLE, None)
        }
    }
}

/// Compute SHA256 over `bytes` and compare against `expected_hex`.
pub fn verify_sha256_hex(bytes: &[u8], expected_hex: &str) -> Result<(), String> {
    let expected: String = expected_hex
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let expected = expected.to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("expected checksum is not a 64-char sha256 hex digest".to_string());
    }
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let computed = format!("{:x}", hasher.finalize());
    if computed == expected {
        Ok(())
    } else {
        Err(format!(
            "sha256 mismatch: expected {expected}, computed {computed}"
        ))
    }
}

/// Find the hex digest for `asset_name` in a `sha256sum`-style document.
/// Handles `hash  name`, `hash *name` (binary marker) and path prefixes.
#[must_use]
pub fn parse_checksum_for_asset(text: &str, asset_name: &str) -> Option<String> {
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let (Some(hash), Some(file)) = (fields.next(), fields.next()) else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let file = file.trim_start_matches('*');
        let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
        if base == asset_name {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Download the platform asset into `dest_dir` and verify its SHA256 from the
/// release checksum document. A checksum document is mandatory; on mismatch
/// the corrupt temp file is removed and an error is returned.
pub async fn download_and_verify(
    config: &UpdateConfig,
    result: &UpdateCheckResult,
    dest_dir: &Path,
) -> Result<PathBuf, String> {
    let asset_name = result
        .asset_name
        .as_deref()
        .filter(|n| !n.is_empty())
        .ok_or("release has no asset for this platform")?;
    let asset_url = result
        .asset_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .ok_or("release asset has no download url")?;
    let checksum_url = result
        .checksum_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .ok_or("release has no checksum asset; refusing an unverified download")?;
    // Defense in depth: never let a hostile asset name escape `dest_dir`.
    let safe_name = asset_name
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .ok_or("invalid asset name in release")?;

    let client = http_client(config)?;
    let sums_text = get_text(&client, config, checksum_url).await?;
    let expected = parse_checksum_for_asset(&sums_text, safe_name)
        .ok_or_else(|| format!("asset '{safe_name}' is not listed in the checksum document"))?;
    let bytes = get_bytes(&client, config, asset_url).await?;

    let dest = dest_dir.to_path_buf();
    let name = safe_name.to_string();
    tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        std::fs::create_dir_all(&dest)
            .map_err(|e| format!("failed to create {}: {e}", dest.display()))?;
        let tmp = dest.join(format!(".{name}.part"));
        let final_path = dest.join(&name);
        if let Err(e) = std::fs::write(&tmp, &bytes) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("failed to write {}: {e}", tmp.display()));
        }
        if let Err(e) = verify_sha256_hex(&bytes, &expected) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        match std::fs::rename(&tmp, &final_path) {
            Ok(()) => {}
            Err(first_error) => {
                // Windows `rename` refuses to clobber an existing file; retry
                // once after removing the previous download.
                let replaced = std::fs::remove_file(&final_path)
                    .and_then(|()| std::fs::rename(&tmp, &final_path));
                if replaced.is_err() {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(format!("failed to move download into place: {first_error}"));
                }
            }
        }
        Ok(final_path)
    })
    .await
    .map_err(|e| format!("download staging task failed: {e}"))?
}

fn staging_dir() -> PathBuf {
    data_dir().join("updates")
}

/// Backing implementation for `fcode update`: `--check`, `--yes`, `--json`.
pub async fn run_cli_update(args: &[String]) -> Result<(), String> {
    let check_only = args.iter().any(|a| a == "--check");
    let assume_yes = args.iter().any(|a| a == "--yes");
    let as_json = args.iter().any(|a| a == "--json");

    let config = UpdateConfig::load();
    let result = check_updates(&config, true).await;

    if as_json {
        let text = serde_json::to_string_pretty(&result)
            .map_err(|e| format!("failed to serialize update result: {e}"))?;
        println!("{text}");
    } else {
        match result.status.as_str() {
            STATUS_DISABLED => println!("Update checks are disabled."),
            STATUS_UP_TO_DATE => {
                println!("fcode {} is up to date.", result.current_version);
            }
            STATUS_UPDATE_AVAILABLE => {
                println!(
                    "Update available: {} -> {}",
                    result.current_version,
                    result.latest_version.as_deref().unwrap_or("?")
                );
                if let Some(url) = &result.release_url {
                    println!("Release: {url}");
                }
                if let Some(notes) = &result.notes_summary {
                    println!("{notes}");
                }
            }
            _ => println!("Update check unavailable (offline or rate limited); try again later."),
        }
    }

    if check_only {
        return Ok(());
    }
    if result.status == STATUS_DISABLED {
        return Err(
            "updates are disabled (FCODE_NO_UPDATE_CHECK=1 or update_check_enabled=false)"
                .to_string(),
        );
    }
    if result.status != STATUS_UPDATE_AVAILABLE {
        return Err("no update available".to_string());
    }
    if !assume_yes {
        return Err("refusing to download an update without --yes".to_string());
    }
    let path = download_and_verify(&config, &result, &staging_dir()).await?;
    if !as_json {
        println!(
            "Downloaded {} (sha256 verified). Replace the running binary with this file to finish updating.",
            path.display()
        );
    }
    Ok(())
}

#[derive(Debug, Default, Deserialize)]
struct StatusQuery {
    #[serde(default)]
    refresh: Option<String>,
}

async fn status_handler(Query(query): Query<StatusQuery>) -> Json<Value> {
    let force_refresh = matches!(
        query.refresh.as_deref().map(str::trim),
        Some("1") | Some("true")
    );
    let config = UpdateConfig::load();
    let result = check_updates(&config, force_refresh).await;
    if crate::posthog::is_egress_allowed_from_env(
        &fcode_provider::config_store::load_settings().unwrap_or_default(),
    ) {
        tokio::spawn(crate::posthog::capture_event(
            "update_checked",
            "daemon",
            json!({ "app_mode": "daemon" }),
        ));
    }
    Json(json!({ "ok": true, "update": result }))
}

async fn apply_handler() -> Json<Value> {
    let config = UpdateConfig::load();
    let result = check_updates(&config, false).await;
    if result.status != STATUS_UPDATE_AVAILABLE {
        return Json(json!({
            "ok": false,
            "error": format!("no update available (status: {})", result.status),
        }));
    }
    match download_and_verify(&config, &result, &staging_dir()).await {
        Ok(path) => Json(json!({
            "ok": true,
            "path": path.display().to_string(),
            "message": "downloaded and sha256-verified; replace the running binary with this file to finish updating",
        })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

/// Update-management routes for the daemon router.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/update/status", get(status_handler))
        .route("/api/v1/update/apply", post(apply_handler))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    /// SHA256 of b"fake-update-payload".
    const FAKE_ASSET_SHA256: &str =
        "214c4a77031876867ef64c9981d2bc2ca9e3c3394877b97d74db6701cf954193";

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        format!("{:x}", hasher.finalize())
    }

    fn test_temp_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("create test temp dir")
    }

    fn expected_asset_name() -> &'static str {
        if cfg!(target_os = "windows") {
            "fcode-windows-x86_64.exe"
        } else if cfg!(target_os = "macos") {
            "fcode-macos-arm64.tar.gz"
        } else {
            "fcode-linux-x86_64.tar.gz"
        }
    }

    fn test_config(port: u16, cache_path: PathBuf, current: &str, disabled: bool) -> UpdateConfig {
        UpdateConfig {
            repo: "ftooling/fcode".to_string(),
            api_base: format!("http://127.0.0.1:{port}"),
            disabled,
            cache_path,
            current_version: current.to_string(),
        }
    }

    fn http_ok(content_type: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn http_status(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn release_json(tag: &str, port: u16) -> String {
        json!({
            "tag_name": tag,
            "name": format!("Release {tag}"),
            "html_url": format!("https://example.test/releases/{tag}"),
            "body": "First line of the notes.\nSecond line.",
            "assets": [
                { "name": "fcode-linux-x86_64.tar.gz", "browser_download_url": format!("http://127.0.0.1:{port}/dl/fcode-linux-x86_64.tar.gz") },
                { "name": "fcode-windows-x86_64.exe", "browser_download_url": format!("http://127.0.0.1:{port}/dl/fcode-windows-x86_64.exe") },
                { "name": "fcode-macos-arm64.tar.gz", "browser_download_url": format!("http://127.0.0.1:{port}/dl/fcode-macos-arm64.tar.gz") },
                { "name": "SHA256SUMS", "browser_download_url": format!("http://127.0.0.1:{port}/sums/SHA256SUMS") },
            ]
        })
        .to_string()
    }

    struct MockApi {
        port: u16,
        hits: Arc<AtomicUsize>,
    }

    /// Minimal HTTP/1.1 mock built directly on tokio's TcpListener (only the
    /// `net` feature is required): releases endpoint, checksum document and
    /// asset downloads with `asset_sha256` served as the asset digest.
    async fn spawn_mock_api(tag: &str, asset_sha256: &str) -> MockApi {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
        let port = listener.local_addr().expect("mock addr").port();
        let hits = Arc::new(AtomicUsize::new(0));
        let release_tag = tag.to_string();
        let digest = asset_sha256.to_string();
        {
            let hits = Arc::clone(&hits);
            tokio::spawn(async move {
                loop {
                    let Ok((socket, _)) = listener.accept().await else {
                        break;
                    };
                    hits.fetch_add(1, Ordering::SeqCst);
                    let mut request = Vec::new();
                    let mut buf = [0_u8; 2048];
                    loop {
                        match socket.try_read(&mut buf) {
                            Ok(n) if n > 0 => {
                                request.extend_from_slice(&buf[..n]);
                                // Respond as soon as the headers are complete;
                                // the client is waiting for our reply.
                                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            Ok(_) => break,
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                if socket.readable().await.is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let request = String::from_utf8_lossy(&request).into_owned();
                    let response = if request.starts_with("GET /repos/") {
                        http_ok("application/json", &release_json(&release_tag, port))
                    } else if request.starts_with("GET /sums/") {
                        let sums = format!(
                            "{digest}  fcode-linux-x86_64.tar.gz\n{digest}  fcode-windows-x86_64.exe\n{digest}  fcode-macos-arm64.tar.gz\n"
                        );
                        http_ok("text/plain", &sums)
                    } else if request.starts_with("GET /dl/") {
                        http_ok("application/octet-stream", "fake-update-payload")
                    } else {
                        http_status("404 Not Found", "{\"message\":\"Not Found\"}")
                    };
                    let bytes = response.as_bytes();
                    let mut offset = 0;
                    while offset < bytes.len() {
                        match socket.try_write(&bytes[offset..]) {
                            Ok(n) => offset += n,
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                if socket.writable().await.is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    drop(socket);
                }
            });
        }
        MockApi { port, hits }
    }

    #[test]
    fn version_comparison_is_numeric_and_v_tolerant() {
        assert!(is_newer_version("1.2.0", "1.2.1"));
        assert!(is_newer_version("v1.2.0", "v1.3.0"));
        assert!(is_newer_version("1.9.0", "1.10.0"));
        assert!(is_newer_version("1.2.3", "v2.0.0"));
        assert!(!is_newer_version("1.2.0", "1.2.0"));
        assert!(!is_newer_version("v1.3.0", "1.3.0"));
        assert!(!is_newer_version("1.3.0", "1.2.9"));
        assert!(!is_newer_version("1.2.0", "not-a-version"));
        assert!(!is_newer_version("garbage", "9.9.9"));
    }

    #[test]
    fn checksum_asset_names_accept_sum_txt_and_sha256_suffixes() {
        assert!(asset_is_checksums("SHA256SUMS"));
        assert!(asset_is_checksums("SHA256SUMS.txt"));
        assert!(asset_is_checksums("fcode-linux.sha256"));
        assert!(!asset_is_checksums("fcode_1.0.2_x64-setup.exe"));
    }

    #[test]
    fn checksum_parsing_handles_markers_and_paths() {
        let digest = sha256_hex(b"fake-update-payload");
        let other = sha256_hex(b"other");
        let text = format!(
            "{other}  fcode-windows-x86_64.exe\n{digest}  dist/fcode-linux-x86_64.tar.gz\n\nnonsense line\n{digest} *fcode-linux-x86_64.tar.gz\n"
        );
        assert_eq!(
            parse_checksum_for_asset(&text, "fcode-linux-x86_64.tar.gz"),
            Some(digest.clone())
        );
        assert_eq!(
            parse_checksum_for_asset(&text, "fcode-windows-x86_64.exe"),
            Some(other)
        );
        assert_eq!(parse_checksum_for_asset(&text, "missing.bin"), None);
        assert_eq!(parse_checksum_for_asset("", "x"), None);
    }

    #[test]
    fn verify_sha256_accepts_match_and_rejects_mismatch() {
        let bytes = b"fake-update-payload";
        let digest = sha256_hex(bytes);
        assert_eq!(digest, FAKE_ASSET_SHA256);
        assert!(verify_sha256_hex(bytes, &digest).is_ok());
        assert!(verify_sha256_hex(bytes, &digest.to_ascii_uppercase()).is_ok());
        let err = verify_sha256_hex(b"tampered-bytes", &digest)
            .expect_err("tampered bytes must not verify");
        assert!(err.contains("sha256 mismatch"));
        assert!(verify_sha256_hex(bytes, "deadbeef").is_err());
    }

    #[tokio::test]
    async fn newer_release_reports_update_available_and_caches() {
        let mock = spawn_mock_api("v99.0.0", FAKE_ASSET_SHA256).await;
        let dir = test_temp_dir();
        let config = test_config(
            mock.port,
            dir.path().join("update-check.json"),
            "1.2.0",
            false,
        );

        let first = check_updates(&config, false).await;
        assert_eq!(first.status, STATUS_UPDATE_AVAILABLE);
        assert!(first.update_available);
        assert_eq!(first.latest_version.as_deref(), Some("v99.0.0"));
        assert!(first.error.is_none());
        assert!(first.release_url.is_some());
        assert!(first.notes_summary.is_some());
        assert!(first.asset_name.is_some());
        assert!(first.asset_url.is_some());
        assert!(first.checksum_url.is_some());
        assert_eq!(first.asset_name.as_deref(), Some(expected_asset_name()));

        // The result must now be cached on disk and served without a second
        // HTTP request.
        let cached = cached_status(&config).expect("cache was written");
        assert_eq!(cached.latest_version.as_deref(), Some("v99.0.0"));
        let second = check_updates(&config, false).await;
        assert_eq!(second.status, STATUS_UPDATE_AVAILABLE);
        assert_eq!(mock.hits.load(Ordering::SeqCst), 1);

        // A forced refresh bypasses the cache.
        let forced = check_updates(&config, true).await;
        assert_eq!(forced.status, STATUS_UPDATE_AVAILABLE);
        assert_eq!(mock.hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn same_tag_reports_up_to_date() {
        let mock = spawn_mock_api("v1.2.0", FAKE_ASSET_SHA256).await;
        let dir = test_temp_dir();
        let config = test_config(
            mock.port,
            dir.path().join("update-check.json"),
            "v1.2.0",
            false,
        );

        let result = check_updates(&config, false).await;
        assert_eq!(result.status, STATUS_UP_TO_DATE);
        assert!(!result.update_available);
        assert_eq!(result.latest_version.as_deref(), Some("v1.2.0"));
    }

    #[tokio::test]
    async fn not_found_degrades_to_unavailable_without_error() {
        // Port 1: connection refused on loopback must flow through the same
        // graceful path as a 404/offline response.
        let dir = test_temp_dir();
        let config = test_config(1, dir.path().join("update-check.json"), "1.2.0", false);

        let result = check_updates(&config, true).await;
        assert_eq!(result.status, STATUS_UNAVAILABLE);
        assert!(!result.update_available);
        assert!(result.error.is_none());
        assert!(cached_status(&config).is_none());
    }

    #[tokio::test]
    async fn disabled_makes_zero_http_calls() {
        let mock = spawn_mock_api("v99.0.0", FAKE_ASSET_SHA256).await;
        let dir = test_temp_dir();
        let config = test_config(
            mock.port,
            dir.path().join("update-check.json"),
            "1.2.0",
            true,
        );

        let result = check_updates(&config, true).await;
        assert_eq!(result.status, STATUS_DISABLED);
        assert!(!result.update_available);
        assert_eq!(mock.hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn download_verifies_matching_sha256() {
        let mock = spawn_mock_api("v99.0.0", FAKE_ASSET_SHA256).await;
        let dir = test_temp_dir();
        let dest = dir.path().join("staging");
        let config = test_config(
            mock.port,
            dir.path().join("update-check.json"),
            "1.2.0",
            false,
        );

        let result = check_updates(&config, true).await;
        assert_eq!(result.status, STATUS_UPDATE_AVAILABLE);
        let path = download_and_verify(&config, &result, &dest)
            .await
            .expect("verified download");
        assert!(path.exists());
        assert_eq!(
            path.file_name().map(|n| n.to_string_lossy().into_owned()),
            Some(expected_asset_name().to_string())
        );
        assert_eq!(
            std::fs::read(&path).expect("read asset"),
            b"fake-update-payload"
        );
    }

    #[tokio::test]
    async fn download_rejects_sha256_mismatch_and_removes_temp_file() {
        let wrong_digest = sha256_hex(b"definitely-not-the-served-bytes");
        let mock = spawn_mock_api("v99.0.0", &wrong_digest).await;
        let dir = test_temp_dir();
        let dest = dir.path().join("staging");
        let config = test_config(
            mock.port,
            dir.path().join("update-check.json"),
            "1.2.0",
            false,
        );

        let result = check_updates(&config, true).await;
        assert_eq!(result.status, STATUS_UPDATE_AVAILABLE);
        let err = download_and_verify(&config, &result, &dest)
            .await
            .expect_err("mismatched checksum must be rejected");
        assert!(err.contains("sha256 mismatch"));
        let asset = expected_asset_name();
        assert!(!dest.join(format!(".{asset}.part")).exists());
        assert!(!dest.join(asset).exists());
    }

    #[tokio::test]
    async fn download_rejects_untrusted_redirect_or_http_host() {
        let dir = test_temp_dir();
        let config = UpdateConfig {
            repo: "ftooling/fcode".to_string(),
            api_base: "https://api.github.com".to_string(),
            disabled: false,
            cache_path: dir.path().join("update-check.json"),
            current_version: "1.0.2".to_string(),
        };
        assert!(validate_updater_url(&config, "https://objects.githubusercontent.com/a/b").is_ok());
        assert!(validate_updater_url(&config, "http://127.0.0.1:9999/evil.exe").is_err());
        assert!(validate_updater_url(&config, "https://evil.example.com/evil.exe").is_err());
        assert!(validate_updater_url(&config, "https://user:pass@github.com/a/b").is_err());
    }
}
