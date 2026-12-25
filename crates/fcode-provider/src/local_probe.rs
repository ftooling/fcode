// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Strict loopback probing for zero-key local model servers.
//!
//! A loopback port is shared by unrelated tools, so probing must never treat a
//! generic HTTP 200 as a local LLM server. Only an HTTP 200 JSON OpenAI
//! `/v1/models` payload with a `data` array of model objects carrying
//! non-empty string `id` values counts as verified. llama.cpp servers that
//! expose model metadata through `/props` also have to serve a JSON
//! `/v1/models` data array; both endpoints must verify.

use std::time::Duration;

use serde_json::Value;

use crate::transport::{HttpRequest, HttpResponse, HttpTransport};

/// Default timeout for one loopback probe request.
pub const LOCAL_PROBE_TIMEOUT: Duration = Duration::from_millis(900);

fn json_content_type(response: &HttpResponse) -> bool {
    match response.header("content-type") {
        Some(value) if !value.trim().is_empty() => value.to_ascii_lowercase().contains("json"),
        _ => true,
    }
}

async fn fetch_json_200(
    transport: &dyn HttpTransport,
    url: String,
    timeout: Duration,
) -> Option<HttpResponse> {
    let request = HttpRequest::get(url)
        .header("accept", "application/json")
        .header("user-agent", concat!("fcode/", env!("CARGO_PKG_VERSION")));
    let response = tokio::time::timeout(timeout, transport.send(request))
        .await
        .ok()?
        .ok()?;
    if response.status != 200 || !json_content_type(&response) {
        return None;
    }
    Some(response)
}

/// Parse an OpenAI-compatible `/v1/models` body strictly.
///
/// Returns model identifiers only when the root is a JSON object with a
/// non-empty `data` array whose entries are objects with non-empty string
/// `id` values. Anything else, including HTML, plain text, `{ "ok": true }`,
/// or partial entries without ids, is rejected.
#[must_use]
pub fn parse_openai_models_json(body: &[u8]) -> Option<Vec<String>> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let data = value.get("data")?.as_array()?;
    if data.is_empty() {
        return None;
    }
    let mut ids = Vec::new();
    for entry in data {
        let object = entry.as_object()?;
        let id = object.get("id")?.as_str()?.trim();
        if id.is_empty() {
            return None;
        }
        if !ids.iter().any(|existing| existing == id) {
            ids.push(id.to_string());
        }
    }
    Some(ids)
}

fn is_loopback_http_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = if let Some(after_bracket) = authority.strip_prefix('[') {
        after_bracket.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "::1" | "localhost")
}

/// Probe one loopback preset and return its verified, real served model ids.
///
/// Requires a loopback URL and an HTTP 200 JSON OpenAI `/v1/models` response.
/// For llama.cpp, a secondary verification path accepts a JSON `data` array
/// plus a JSON `/props` document that supplies a model alias or path, and still
/// requires both endpoints to be valid JSON.
pub async fn probe_local_preset(
    transport: &dyn HttpTransport,
    preset_id: &str,
    base_url: &str,
    timeout: Duration,
) -> Option<Vec<String>> {
    let base = base_url.trim_end_matches('/');
    if !is_loopback_http_url(base) {
        return None;
    }
    let response = fetch_json_200(transport, format!("{base}/models"), timeout).await?;
    if let Some(models) = parse_openai_models_json(&response.body) {
        return Some(models);
    }
    if preset_id != "llamacpp" {
        return None;
    }
    let models_json: Value = serde_json::from_slice(&response.body).ok()?;
    let data = models_json.get("data")?.as_array()?;
    if data.is_empty() || !data.iter().all(Value::is_object) {
        return None;
    }
    let origin = base.strip_suffix("/v1").unwrap_or(base);
    let props_response = fetch_json_200(transport, format!("{origin}/props"), timeout).await?;
    let props: Value = serde_json::from_slice(&props_response.body).ok()?;
    let data_id = data
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str))
        .map(str::trim)
        .find(|id| !id.is_empty())
        .map(str::to_string);
    if let Some(id) = data_id {
        return Some(vec![id]);
    }
    if let Some(alias) = props
        .get("model_alias")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(vec![alias.to_string()]);
    }
    let model_path = props
        .get("model_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let basename = model_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(model_path)
        .trim();
    (!basename.is_empty()).then(|| vec![basename.to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    struct FixtureTransport {
        status: u16,
        content_type: &'static str,
        body: &'static str,
    }

    #[async_trait]
    impl HttpTransport for FixtureTransport {
        async fn send(&self, _request: HttpRequest) -> Result<HttpResponse, crate::ProviderError> {
            Ok(HttpResponse::new(
                self.status,
                [("content-type".to_string(), self.content_type.to_string())],
                self.body.as_bytes().to_vec(),
            ))
        }
    }

    fn fixture(status: u16, content_type: &'static str, body: &'static str) -> FixtureTransport {
        FixtureTransport {
            status,
            content_type,
            body,
        }
    }

    #[tokio::test]
    async fn unrelated_html_or_small_json_is_not_discovered() {
        let html = fixture(200, "text/html", "<html><body>hello</body></html>");
        assert!(
            probe_local_preset(
                &html,
                "llamacpp",
                "http://127.0.0.1:8080/v1",
                LOCAL_PROBE_TIMEOUT
            )
            .await
            .is_none()
        );
        let ok_json = fixture(200, "application/json", r#"{"ok":true}"#);
        assert!(
            probe_local_preset(
                &ok_json,
                "llamacpp",
                "http://127.0.0.1:8080/v1",
                LOCAL_PROBE_TIMEOUT
            )
            .await
            .is_none()
        );
        let json_wrong_type = fixture(200, "text/plain", r#"{"data":[{"id":"x"}]}"#);
        assert!(
            probe_local_preset(
                &json_wrong_type,
                "llamacpp",
                "http://127.0.0.1:8080/v1",
                LOCAL_PROBE_TIMEOUT
            )
            .await
            .is_none()
        );
        let not_found = fixture(404, "application/json", r#"{"data":[{"id":"x"}]}"#);
        assert!(
            probe_local_preset(
                &not_found,
                "llamacpp",
                "http://127.0.0.1:8080/v1",
                LOCAL_PROBE_TIMEOUT
            )
            .await
            .is_none()
        );
        let empty_id = fixture(200, "application/json", r#"{"data":[{"id":"   "}]}"#);
        assert!(
            probe_local_preset(
                &empty_id,
                "llamacpp",
                "http://127.0.0.1:8080/v1",
                LOCAL_PROBE_TIMEOUT
            )
            .await
            .is_none()
        );
    }

    #[tokio::test]
    async fn valid_openai_models_selects_the_real_model_id() {
        let server = fixture(
            200,
            "application/json",
            r#"{"data":[{"id":"qwen2.5-coder-7b-instruct","object":"model"}]}"#,
        );
        let models = probe_local_preset(
            &server,
            "llamacpp",
            "http://127.0.0.1:8080/v1",
            LOCAL_PROBE_TIMEOUT,
        )
        .await
        .expect("verified local server");
        assert_eq!(models, vec!["qwen2.5-coder-7b-instruct".to_string()]);
    }

    #[test]
    fn strict_parser_rejects_partial_and_empty_entries() {
        assert!(parse_openai_models_json(br#"{"data":[]}"#).is_none());
        assert!(parse_openai_models_json(br#"{"data":[{"id":42}]}"#).is_none());
        assert!(parse_openai_models_json(br#"{"data":[{"id":"a"},{}]}"#).is_none());
        assert_eq!(
            parse_openai_models_json(br#"{"data":[{"id":"a"},{"id":"a"},{"id":"b"}]}"#),
            Some(vec!["a".to_string(), "b".to_string()])
        );
    }
}
