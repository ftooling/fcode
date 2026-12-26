// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Credential-free web access for the agent loop.
//!
//! Both tools are SSRF guarded: HTTPS only, credentials rejected, metadata
//! names rejected, DNS answers checked with [`fcode_mcp::is_blocked_ip`] before
//! the connection, and the validated address pinned into the HTTP client so a
//! second DNS answer cannot redirect the socket. Redirects are followed
//! manually up to [`MAX_REDIRECTS`] hops, re-validating scheme, host, SSRF
//! rules, DNS pinning, and cycle detection on every hop.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::time::Duration;

use fcode_mcp::ssrf::is_blocked_ip;
use url::Url;

/// Maximum accepted response body (1 MiB).
pub const MAX_FETCH_BYTES: usize = 1024 * 1024;
/// HTTP timeout.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Maximum number of SSRF-validated redirects followed per request.
pub const MAX_REDIRECTS: usize = 5;
/// Maximum retry attempts for transient upstream errors (429/502/503/504/connect timeout).
pub const MAX_RETRIES: usize = 2;

/// A fetched page.
pub struct Fetched {
    /// Final URL after SSRF-validated redirects.
    pub url: String,
    /// Content type header.
    pub content_type: String,
    /// Decoded body, bounded by [`MAX_FETCH_BYTES`].
    pub body: String,
}

fn is_transient_status(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 502 | 503 | 504)
}

fn format_http_error(status: reqwest::StatusCode, host: &str, url: &Url) -> String {
    let code = status.as_u16();
    let hint = match code {
        401 | 403 => " (access denied or bot protection; site may block automated HTTP clients)",
        404 | 410 => " (page not found; check the URL path)",
        429 => " (rate limited after retries; retry later)",
        500..=599 => " (upstream server error)",
        _ => "",
    };
    format!("HTTP {code} from {host} for {url}{hint}")
}

fn resolve_redirect_target(base: &Url, location: &str) -> Result<Url, String> {
    let joined = base
        .join(location.trim())
        .map_err(|error| format!("invalid redirect target `{location}`: {error}"))?;
    validate_url(joined.as_str())
}

fn redirect_key(url: &Url) -> String {
    let mut normalized = url.clone();
    normalized.set_fragment(None);
    normalized.to_string()
}

fn next_redirect_url(
    current_url: &Url,
    status: reqwest::StatusCode,
    location: Option<&str>,
    redirects: usize,
    raw_url: &str,
    visited: &mut HashSet<String>,
) -> Result<Url, String> {
    if redirects >= MAX_REDIRECTS {
        return Err(format!(
            "too many redirects (>{MAX_REDIRECTS}) while fetching {raw_url} (last: {current_url})"
        ));
    }
    let host = current_url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']']);
    let location = location.ok_or_else(|| {
        format!(
            "redirect HTTP {} from {host} missing Location header",
            status.as_u16()
        )
    })?;
    let next_url = resolve_redirect_target(current_url, location)?;
    if !visited.insert(redirect_key(&next_url)) {
        return Err(format!("redirect loop detected at {next_url}"));
    }
    Ok(next_url)
}

fn decode_body_with_charset(body: &[u8], content_type: &str) -> String {
    let _ = content_type;
    String::from_utf8_lossy(body).to_string()
}

fn validate_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|error| format!("URL parse error: {error}"))?;
    if url.scheme() != "https" {
        return Err("web access requires https://".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL must not contain credentials".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "URL has no host".to_string())?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    if matches!(
        host.as_str(),
        "localhost"
            | "metadata"
            | "metadata.google.internal"
            | "metadata.azure.internal"
            | "instance-data"
            | "instance-data.ec2.internal"
    ) || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(format!("host `{host}` is not publicly routable"));
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>()
        && is_blocked_ip(ip)
    {
        return Err(format!("address `{ip}` is not publicly routable"));
    }
    Ok(url)
}

async fn resolve_pinned(url: &Url) -> Result<SocketAddr, String> {
    let host = url
        .host_str()
        .ok_or_else(|| "URL has no host".to_string())?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().unwrap_or(443);
    let addresses = tokio::net::lookup_host((host, port))
        .await
        .map_err(|error| format!("DNS resolution failed: {error}"))?
        .collect::<Vec<_>>();
    if addresses.is_empty() {
        return Err("DNS returned no addresses".to_string());
    }
    fcode_mcp::guard_resolved_addresses(
        &addresses
            .iter()
            .map(|address| address.ip())
            .collect::<Vec<_>>(),
    )
    .map_err(|error| error.to_string())?;
    Ok(addresses[0])
}

/// Fetch a public HTTPS resource with the SSRF guard, manual redirect
/// validation, bounded retries for transient errors, and a bounded body.
///
/// # Errors
///
/// Returns an actionable message for a non-HTTPS or blocked URL, DNS failure,
/// redirect limit/loop, HTTP failure, timeout, or a body over the limit.
pub async fn fetch(raw_url: &str, accept: &str) -> Result<Fetched, String> {
    let mut current_url = validate_url(raw_url)?;
    let mut visited = HashSet::new();
    visited.insert(redirect_key(&current_url));
    let mut redirects = 0usize;
    let deadline = tokio::time::Instant::now() + FETCH_TIMEOUT;

    let (final_url, response, host) = loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(format!(
                "HTTP request timed out after {}s for {current_url}",
                FETCH_TIMEOUT.as_secs()
            ));
        }
        let pinned = resolve_pinned(&current_url).await?;
        let host = current_url
            .host_str()
            .unwrap_or_default()
            .trim_matches(['[', ']'])
            .to_string();
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10).min(remaining))
            .timeout(remaining)
            .user_agent(concat!("fcode/", env!("CARGO_PKG_VERSION")))
            .resolve(&host, pinned)
            .build()
            .map_err(|error| format!("HTTP client: {error}"))?;

        let mut attempt = 0usize;
        let response = loop {
            let attempt_remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if attempt_remaining.is_zero() {
                return Err(format!(
                    "HTTP request timed out after {}s for {current_url}",
                    FETCH_TIMEOUT.as_secs()
                ));
            }
            match client
                .get(current_url.clone())
                .header("accept", accept)
                .timeout(attempt_remaining)
                .send()
                .await
            {
                Ok(resp) if is_transient_status(resp.status()) && attempt < MAX_RETRIES => {
                    attempt += 1;
                    let backoff = Duration::from_millis(250 * (1u64 << (attempt - 1)));
                    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if left <= backoff {
                        break resp;
                    }
                    tokio::time::sleep(backoff).await;
                }
                Ok(resp) => break resp,
                Err(error)
                    if (error.is_timeout() || error.is_connect()) && attempt < MAX_RETRIES =>
                {
                    attempt += 1;
                    let backoff = Duration::from_millis(250 * (1u64 << (attempt - 1)));
                    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if left <= backoff {
                        return Err(format!(
                            "HTTP request timed out after {}s for {current_url}: {error}",
                            FETCH_TIMEOUT.as_secs()
                        ));
                    }
                    tokio::time::sleep(backoff).await;
                }
                Err(error) if error.is_timeout() => {
                    return Err(format!(
                        "HTTP request timed out after {}s for {current_url}: {error}",
                        FETCH_TIMEOUT.as_secs()
                    ));
                }
                Err(error) => {
                    return Err(format!("HTTP request failed for {current_url}: {error}"));
                }
            }
        };

        if response.status().is_redirection() {
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok());
            current_url = next_redirect_url(
                &current_url,
                response.status(),
                location,
                redirects,
                raw_url,
                &mut visited,
            )?;
            redirects += 1;
            continue;
        }

        break (current_url, response, host);
    };

    if !response.status().is_success() {
        return Err(format_http_error(response.status(), &host, &final_url));
    }
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();
    if let Some(length) = response.content_length()
        && length > MAX_FETCH_BYTES as u64
    {
        return Err(format!(
            "response is {length} bytes; limit is {MAX_FETCH_BYTES}"
        ));
    }
    let mut response = response;
    let mut body = Vec::new();
    while let Some(chunk) = {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return Err(format!(
                "HTTP request timed out after {}s while reading {final_url}",
                FETCH_TIMEOUT.as_secs()
            ));
        }
        tokio::time::timeout(left, response.chunk())
            .await
            .map_err(|_| {
                format!(
                    "HTTP request timed out after {}s while reading {final_url}",
                    FETCH_TIMEOUT.as_secs()
                )
            })?
            .map_err(|error| format!("read body from {final_url}: {error}"))?
    } {
        if body.len().saturating_add(chunk.len()) > MAX_FETCH_BYTES {
            return Err(format!("response exceeds {MAX_FETCH_BYTES} bytes"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Fetched {
        url: final_url.to_string(),
        body: decode_body_with_charset(&body, &content_type),
        content_type,
    })
}

fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&mdash;", "-")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
}

/// Convert an HTML document into a compact Markdown approximation.
#[must_use]
pub fn html_to_markdown(html: &str) -> String {
    let mut text = html.to_string();
    for tag in ["script", "style", "noscript", "template", "svg"] {
        let open = format!("<{tag}");
        while let Some(start) = text.to_ascii_lowercase().find(&open) {
            let Some(close) = text.to_ascii_lowercase()[start..]
                .find(&format!("</{tag}>"))
                .map(|offset| start + offset + tag.len() + 3)
            else {
                text.truncate(start);
                break;
            };
            text.replace_range(start..close, "");
        }
    }
    let mut output = String::new();
    let mut in_code = false;
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in text.chars() {
        if ch == '<' {
            in_tag = true;
            tag.clear();
            continue;
        }
        if in_tag {
            if ch == '>' {
                in_tag = false;
                let name = tag
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches('/')
                    .to_ascii_lowercase();
                let closing = tag.starts_with('/');
                match name.as_str() {
                    "p" | "div" | "section" | "article" | "header" | "footer" | "tr" => {
                        if !output.ends_with("\n\n") {
                            output.push_str("\n\n");
                        }
                    }
                    "br" => output.push('\n'),
                    "li" => {
                        if !output.ends_with('\n') {
                            output.push('\n');
                        }
                        output.push_str("- ");
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        output.push_str("\n\n");
                        if !closing {
                            let level = name[1..].parse::<usize>().unwrap_or(1);
                            output.push_str(&"#".repeat(level));
                            output.push(' ');
                        }
                    }
                    "pre" => {
                        in_code = !closing;
                        output.push_str("\n```\n");
                    }
                    "code" if !in_code => output.push('`'),
                    "td" | "th" => output.push(' '),
                    _ => {}
                }
            } else {
                tag.push(ch);
            }
            continue;
        }
        output.push(ch);
    }
    let mut cleaned = decode_entities(&output);
    while cleaned.contains("\n\n\n") {
        cleaned = cleaned.replace("\n\n\n", "\n\n");
    }
    let mut lines = cleaned
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    let trimmed = lines.trim().to_string();
    lines = trimmed;
    if lines.len() > 60_000 {
        let mut end = 60_000;
        while end > 0 && !lines.is_char_boundary(end) {
            end -= 1;
        }
        lines.truncate(end);
        lines.push_str("\n… truncated");
    }
    lines
}

/// Fetch a page and convert HTML to Markdown; JSON/text pass through.
///
/// # Errors
///
/// See [`fetch`].
pub async fn web_fetch(url: &str) -> Result<String, String> {
    let fetched = fetch(
        url,
        "text/html,application/xhtml+xml,text/plain,application/json;q=0.9,*/*;q=0.1",
    )
    .await?;
    let mut out = format!(
        "URL: {}\nContent-Type: {}\n\n",
        fetched.url, fetched.content_type
    );
    if fetched.content_type.contains("html") {
        out.push_str(&html_to_markdown(&fetched.body));
    } else {
        out.push_str(&fetched.body);
    }
    if out.len() > 60_000 {
        let mut end = 60_000;
        while end > 0 && !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push_str("\n… truncated");
    }
    Ok(out)
}

fn safe_package_name(name: &str, allow_slash: bool) -> Result<&str, String> {
    if name.is_empty()
        || name.len() > 160
        || !name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'-' | b'_' | b'.' | b'@' | b'+')
                || (allow_slash && byte == b'/')
        })
    {
        return Err("package name contains forbidden characters".to_string());
    }
    if name
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err("package name contains a forbidden path segment".to_string());
    }
    Ok(name)
}

/// Credential-free public metadata lookup.
///
/// # Errors
///
/// Returns a validation or network error.
pub async fn docs_lookup(
    ecosystem: &str,
    name: &str,
    version: Option<&str>,
) -> Result<String, String> {
    let name = safe_package_name(name, ecosystem == "github")?;
    let (url, accept) = match ecosystem {
        "crates" => (
            format!("https://crates.io/api/v1/crates/{name}"),
            "application/json",
        ),
        "docsrs" => (
            format!("https://docs.rs/{name}/latest/"),
            "text/html,text/plain",
        ),
        "npm" => (
            format!("https://registry.npmjs.org/{name}/latest"),
            "application/json",
        ),
        "pypi" => (
            format!("https://pypi.org/pypi/{name}/json"),
            "application/json",
        ),
        "github" => {
            let parts = name.split('/').collect::<Vec<_>>();
            if parts.len() != 2 {
                return Err("github lookup expects `owner/repo`".to_string());
            }
            (
                format!("https://api.github.com/repos/{name}"),
                "application/vnd.github+json",
            )
        }
        other => {
            return Err(format!(
                "unknown ecosystem `{other}`; use crates, docsrs, npm, pypi, or github"
            ));
        }
    };
    let fetched = fetch(&url, accept).await?;
    let mut out = format!("source: {url}\n");
    if let Some(version) = version
        && !version.is_empty()
    {
        out.push_str(&format!("requested version: {version}\n"));
    }
    out.push('\n');
    if fetched.content_type.contains("json") {
        let value: serde_json::Value = serde_json::from_str(&fetched.body)
            .map_err(|error| format!("metadata is not JSON: {error}"))?;
        let summary = match ecosystem {
            "crates" => {
                let krate = &value["crate"];
                serde_json::json!({
                    "name": krate["name"],
                    "description": krate["description"],
                    "max_version": krate["max_version"],
                    "downloads": krate["downloads"],
                    "repository": krate["repository"],
                    "documentation": krate["documentation"],
                    "homepage": krate["homepage"],
                })
            }
            "npm" => serde_json::json!({
                "name": value["name"],
                "version": value["version"],
                "description": value["description"],
                "homepage": value["homepage"],
                "repository": value["repository"],
                "license": value["license"],
            }),
            "pypi" => serde_json::json!({
                "name": value["info"]["name"],
                "version": value["info"]["version"],
                "summary": value["info"]["summary"],
                "home_page": value["info"]["home_page"],
                "project_urls": value["info"]["project_urls"],
            }),
            "github" => serde_json::json!({
                "full_name": value["full_name"],
                "description": value["description"],
                "language": value["language"],
                "stars": value["stargazers_count"],
                "license": value["license"]["spdx_id"],
                "html_url": value["html_url"],
                "updated_at": value["updated_at"],
            }),
            _ => value,
        };
        out.push_str(&serde_json::to_string_pretty(&summary).unwrap_or_default());
    } else {
        out.push_str(&html_to_markdown(&fetched.body));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_https_and_metadata_urls_are_rejected() {
        for url in [
            "http://example.com/",
            "https://user:pass@example.com/",
            "https://localhost/",
            "https://metadata.google.internal/",
            "https://169.254.169.254/latest/meta-data/",
            "https://127.0.0.1:8899/",
            "https://[::ffff:10.0.0.1]/",
        ] {
            assert!(validate_url(url).is_err(), "{url} should be rejected");
        }
        assert!(validate_url("https://docs.rs/serde/latest/").is_ok());
    }

    #[test]
    fn html_conversion_strips_scripts_and_keeps_structure() {
        let html = "<html><head><style>.x{}</style><script>alert(1)</script></head>\
                    <body><h1>Title</h1><p>Hello &amp; welcome.</p>\
                    <ul><li>one</li><li>two</li></ul>\
                    <pre><code>fn main() {}</code></pre><p>Bye</p></body></html>";
        let markdown = html_to_markdown(html);
        assert!(markdown.contains("# Title"), "{markdown}");
        assert!(markdown.contains("Hello & welcome."), "{markdown}");
        assert!(markdown.contains("- one"), "{markdown}");
        assert!(markdown.contains("```"), "{markdown}");
        assert!(!markdown.contains("alert(1)"), "{markdown}");
        assert!(!markdown.contains(".x{}"), "{markdown}");
    }

    #[test]
    fn package_names_reject_path_and_scheme_injection() {
        assert!(safe_package_name("serde", false).is_ok());
        assert!(safe_package_name("owner/repo", true).is_ok());
        assert!(safe_package_name("../etc/passwd", false).is_err());
        assert!(safe_package_name("name?x=1", false).is_err());
        assert!(safe_package_name("owner/repo", true).is_ok());
        assert!(safe_package_name("owner/repo/extra", true).is_ok());
        assert!(safe_package_name("..", false).is_err());
        assert!(safe_package_name("owner/../x", true).is_err());
    }

    #[test]
    fn redirect_target_revalidates_ssrf_and_scheme() {
        let base = Url::parse("https://example.com/docs/start").unwrap();
        assert_eq!(
            resolve_redirect_target(&base, "/docs/next")
                .unwrap()
                .as_str(),
            "https://example.com/docs/next"
        );
        assert!(resolve_redirect_target(&base, "http://example.com/insecure").is_err());
        assert!(resolve_redirect_target(&base, "https://127.0.0.1/admin").is_err());
        assert!(resolve_redirect_target(&base, "https://metadata.google.internal/").is_err());
    }

    #[test]
    fn http_error_message_includes_actionable_hint() {
        let url = Url::parse("https://example.com/private").unwrap();
        let err = format_http_error(reqwest::StatusCode::FORBIDDEN, "example.com", &url);
        assert!(err.contains("403"), "{err}");
        assert!(err.contains("bot protection"), "{err}");
        let err404 = format_http_error(reqwest::StatusCode::NOT_FOUND, "example.com", &url);
        assert!(err404.contains("not found"), "{err404}");
        let err429 = format_http_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "example.com", &url);
        assert!(err429.contains("rate limited"), "{err429}");
        let err502 = format_http_error(reqwest::StatusCode::BAD_GATEWAY, "example.com", &url);
        assert!(err502.contains("upstream server error"), "{err502}");
    }

    #[test]
    fn redirect_guard_catches_multi_hop_cycles_hop_limits_and_missing_location() {
        let a = Url::parse("https://example.com/a").unwrap();
        let mut visited = HashSet::from([redirect_key(&a)]);
        let frag_err = next_redirect_url(
            &a,
            reqwest::StatusCode::FOUND,
            Some("/a#section"),
            0,
            a.as_str(),
            &mut visited,
        )
        .expect_err("fragment-only redirect must be rejected as cycle");
        assert!(frag_err.contains("redirect loop"), "{frag_err}");
        let b = next_redirect_url(
            &a,
            reqwest::StatusCode::MOVED_PERMANENTLY,
            Some("/b"),
            0,
            a.as_str(),
            &mut visited,
        )
        .expect("hop 1 allowed");
        assert_eq!(b.as_str(), "https://example.com/b");
        let loop_err = next_redirect_url(
            &b,
            reqwest::StatusCode::FOUND,
            Some("/a"),
            1,
            a.as_str(),
            &mut visited,
        )
        .expect_err("A->B->A cycle must be rejected");
        assert!(loop_err.contains("redirect loop"), "{loop_err}");

        let hop_err = next_redirect_url(
            &b,
            reqwest::StatusCode::FOUND,
            Some("/c"),
            MAX_REDIRECTS,
            a.as_str(),
            &mut visited,
        )
        .expect_err(">MAX_REDIRECTS must be rejected");
        assert!(hop_err.contains("too many redirects"), "{hop_err}");

        let missing_err = next_redirect_url(
            &b,
            reqwest::StatusCode::FOUND,
            None,
            0,
            a.as_str(),
            &mut visited,
        )
        .expect_err("missing Location must fail");
        assert!(missing_err.contains("missing Location"), "{missing_err}");

        assert!(is_transient_status(reqwest::StatusCode::TOO_MANY_REQUESTS));
        assert!(is_transient_status(reqwest::StatusCode::BAD_GATEWAY));
        assert!(is_transient_status(
            reqwest::StatusCode::SERVICE_UNAVAILABLE
        ));
        assert!(is_transient_status(reqwest::StatusCode::GATEWAY_TIMEOUT));
        assert!(!is_transient_status(reqwest::StatusCode::NOT_FOUND));
        assert!(!is_transient_status(reqwest::StatusCode::FORBIDDEN));
    }
}
