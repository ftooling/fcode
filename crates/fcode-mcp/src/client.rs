// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! External MCP client tool discovery and invocation over stdio, Streamable
//! HTTP, and legacy HTTP+SSE transports.
//!
//! The client speaks newline-delimited JSON-RPC for stdio and the MCP
//! Streamable HTTP / SSE wire shapes for HTTP. Remote URLs reuse the crate's
//! SSRF validation while explicit loopback servers configured by the host or
//! user are allowed without DNS.

use std::collections::BTreeMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, mpsc, oneshot};
use url::Url;

use crate::ssrf::{SsrfGuard, guard_resolved_addresses, is_blocked_ip};

/// Default connect/initialize timeout.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Default per-request (list/call) timeout.
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// MCP protocol revision advertised by the fcode client.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";
/// Smallest accepted per-server timeout.
pub const MIN_SERVER_TIMEOUT_MS: u64 = 250;
/// Largest accepted per-server timeout.
pub const MAX_SERVER_TIMEOUT_MS: u64 = 120_000;
/// Maximum buffered JSON-RPC line/frame/body size.
const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum tools accepted from a single MCP server.
const MAX_DISCOVERED_TOOLS: usize = 512;

/// Failure while connecting to or invoking an external MCP server.
#[derive(Debug, Error)]
pub enum McpClientError {
    /// Invalid server configuration.
    #[error("invalid MCP server config: {0}")]
    Config(String),
    /// URL rejected by the security guard.
    #[error("MCP URL rejected: {0}")]
    Url(String),
    /// Process/transport failure.
    #[error("MCP transport error: {0}")]
    Transport(String),
    /// JSON-RPC error response from the server.
    #[error("MCP server error: {0}")]
    Protocol(String),
    /// Request timed out.
    #[error("MCP server timed out: {0}")]
    Timeout(String),
    /// Streamable HTTP server expired the cached session id.
    #[error("MCP HTTP session expired")]
    SessionExpired,
}

/// One external MCP server configuration.
#[derive(Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    /// Unique server name within one session.
    pub name: String,
    /// Transport label: `stdio`, `streamable_http`/`http`, or `sse`.
    #[serde(default = "default_transport", alias = "type")]
    pub transport: String,
    /// Executable for stdio servers.
    #[serde(default)]
    pub command: String,
    /// Arguments for stdio servers.
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional working directory for stdio servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Extra environment variables for stdio servers.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// URL for HTTP/SSE servers.
    #[serde(default)]
    pub url: Option<String>,
    /// Extra HTTP headers for HTTP/SSE servers.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Optional bearer token injected as `Authorization: Bearer`.
    #[serde(default)]
    pub bearer_token: Option<String>,
    /// Per-server timeout in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Whether the server is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Host-injected trust flag for headless auto-approval policy.
    #[serde(default)]
    pub trusted: Option<bool>,
    /// Tool names (original or namespaced) explicitly disabled for this server.
    #[serde(default)]
    pub disabled_tools: Vec<String>,
}

impl std::fmt::Debug for McpServerConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpServerConfig")
            .field("name", &self.name)
            .field("transport", &self.transport)
            .field("command", &self.command)
            .field("args_count", &self.args.len())
            .field("cwd", &self.cwd)
            .field("env_keys", &self.env.keys().collect::<Vec<_>>())
            .field("url", &self.url)
            .field("header_keys", &self.headers.keys().collect::<Vec<_>>())
            .field("has_bearer_token", &self.bearer_token.is_some())
            .field("timeout_ms", &self.timeout_ms)
            .field("enabled", &self.enabled)
            .field("trusted", &self.trusted)
            .field("disabled_tools_count", &self.disabled_tools.len())
            .finish()
    }
}

fn default_transport() -> String {
    "stdio".to_string()
}

fn default_true() -> bool {
    true
}

impl McpServerConfig {
    /// Parse the normalized transport kind.
    ///
    /// # Errors
    ///
    /// Returns [`McpClientError::Config`] for an unknown transport label.
    pub fn transport_kind(&self) -> Result<McpTransportKind, McpClientError> {
        McpTransportKind::parse(&self.transport)
    }

    /// Validate the server name and transport-specific required fields without
    /// blocking DNS resolution. URL resolution is validated asynchronously by
    /// [`McpClient::connect`].
    ///
    /// # Errors
    ///
    /// Returns [`McpClientError::Config`] when required fields are missing or
    /// out of range.
    pub fn validate_fields(&self) -> Result<(), McpClientError> {
        if self.name.trim().is_empty() || self.name.len() > 96 {
            return Err(McpClientError::Config(
                "server name must be 1..=96 characters".to_string(),
            ));
        }
        if let Some(timeout_ms) = self.timeout_ms
            && !(MIN_SERVER_TIMEOUT_MS..=MAX_SERVER_TIMEOUT_MS).contains(&timeout_ms)
        {
            return Err(McpClientError::Config(format!(
                "timeout_ms must be between {MIN_SERVER_TIMEOUT_MS} and {MAX_SERVER_TIMEOUT_MS}"
            )));
        }
        self.canonical_cwd()?;
        match self.transport_kind()? {
            McpTransportKind::Stdio => {
                if self.command.trim().is_empty() {
                    return Err(McpClientError::Config(format!(
                        "stdio MCP server `{}` requires command",
                        self.name
                    )));
                }
                if self
                    .command
                    .contains(['\0', '\n', '\r', ';', '|', '&', '`', '$'])
                {
                    return Err(McpClientError::Config(format!(
                        "stdio MCP server `{}` command must not contain shell syntax",
                        self.name
                    )));
                }
            }
            McpTransportKind::StreamableHttp | McpTransportKind::Sse => {
                let url = self
                    .url
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        McpClientError::Config(format!(
                            "HTTP MCP server `{}` requires url",
                            self.name
                        ))
                    })?;
                validate_mcp_url_syntax(url)?;
            }
        }
        Ok(())
    }

    /// Resolve and validate the optional stdio working directory.
    ///
    /// # Errors
    ///
    /// Returns [`McpClientError::Config`] when the configured path is empty,
    /// contains control characters, cannot be canonicalized, or is not a
    /// directory.
    pub fn canonical_cwd(&self) -> Result<Option<std::path::PathBuf>, McpClientError> {
        let Some(raw) = self.cwd.as_deref() else {
            return Ok(None);
        };
        if raw.trim().is_empty() {
            return Err(McpClientError::Config(format!(
                "MCP server `{}` cwd must not be empty",
                self.name
            )));
        }
        if raw.chars().any(char::is_control) {
            return Err(McpClientError::Config(format!(
                "MCP server `{}` cwd must not contain control characters",
                self.name
            )));
        }
        let canonical = std::fs::canonicalize(raw).map_err(|error| {
            McpClientError::Config(format!(
                "MCP server `{}` cwd `{raw}` is not an existing canonical directory: {error}",
                self.name
            ))
        })?;
        if !canonical.is_dir() {
            return Err(McpClientError::Config(format!(
                "MCP server `{}` cwd `{raw}` is not a directory",
                self.name
            )));
        }
        Ok(Some(canonical))
    }

    /// Validate the server name, transport fields, and URL (including DNS).
    ///
    /// # Errors
    ///
    /// Returns [`McpClientError::Config`] or [`McpClientError::Url`] when the
    /// configuration is invalid or unsafe.
    pub fn validate(&self) -> Result<(), McpClientError> {
        self.validate_fields()?;
        if let Some(url) = self
            .url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            && matches!(
                self.transport_kind()?,
                McpTransportKind::StreamableHttp | McpTransportKind::Sse
            )
        {
            validate_mcp_url(url)?;
        }
        Ok(())
    }

    fn timeout(&self) -> Duration {
        let ms = self
            .timeout_ms
            .unwrap_or(u64::try_from(DEFAULT_CALL_TIMEOUT.as_millis()).unwrap_or(30_000))
            .clamp(MIN_SERVER_TIMEOUT_MS, MAX_SERVER_TIMEOUT_MS);
        Duration::from_millis(ms)
    }
}

/// Supported external MCP transports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTransportKind {
    /// Child process over newline-delimited JSON-RPC.
    Stdio,
    /// MCP Streamable HTTP POST with JSON or SSE responses.
    StreamableHttp,
    /// Legacy HTTP+SSE dual-endpoint transport.
    Sse,
}

impl McpTransportKind {
    /// Parse a transport label.
    ///
    /// # Errors
    ///
    /// Returns [`McpClientError::Config`] for an unknown label.
    pub fn parse(raw: &str) -> Result<Self, McpClientError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "stdio" => Ok(Self::Stdio),
            "streamable_http" | "streamable-http" | "http" => Ok(Self::StreamableHttp),
            "sse" => Ok(Self::Sse),
            other => Err(McpClientError::Config(format!(
                "unknown MCP transport `{other}`; use stdio, streamable_http, or sse"
            ))),
        }
    }
}

/// One tool discovered from an external MCP server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalMcpTool {
    /// Original MCP tool name.
    pub name: String,
    /// Description advertised by the server.
    pub description: String,
    /// JSON Schema for the tool arguments.
    pub input_schema: Value,
}

/// Validate one MCP HTTP URL.
///
/// Remote URLs must be HTTPS and pass [`SsrfGuard`] plus DNS resolution checks.
/// Explicit loopback hosts (`127.0.0.1`, `localhost`, `::1`) are allowed over
/// `http://` or `https://` for host-injected local servers.
///
/// # Errors
///
/// Returns [`McpClientError::Url`] when the URL is unsafe or malformed.
pub fn validate_mcp_url(raw: &str) -> Result<Url, McpClientError> {
    let (url, resolve) = validate_mcp_url_syntax(raw)?;
    if let Some((host, port)) = resolve {
        let addresses = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|error| McpClientError::Url(format!("DNS resolution failed: {error}")))?
            .map(|addr| addr.ip())
            .collect::<Vec<_>>();
        verify_resolved_addresses(&addresses)?;
    }
    Ok(url)
}

/// Async URL validation used by connect paths so DNS resolution cannot block a
/// Tokio worker thread.
///
/// # Errors
///
/// Returns [`McpClientError::Url`] when the URL is unsafe or resolution fails.
pub async fn validate_mcp_url_async(raw: &str) -> Result<Url, McpClientError> {
    Ok(validate_mcp_url_pinned(raw).await?.url)
}

struct ValidatedMcpUrl {
    url: Url,
    pinned: Option<(String, Vec<SocketAddr>)>,
}

async fn validate_mcp_url_pinned(raw: &str) -> Result<ValidatedMcpUrl, McpClientError> {
    let (url, resolve) = validate_mcp_url_syntax(raw)?;
    let Some((host, port)) = resolve else {
        return Ok(ValidatedMcpUrl { url, pinned: None });
    };
    let addresses = if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        let lookup = tokio::time::timeout(
            Duration::from_secs(5),
            tokio::net::lookup_host((host.as_str(), port)),
        )
        .await
        .map_err(|_| McpClientError::Url("DNS resolution timed out".to_string()))?
        .map_err(|error| McpClientError::Url(format!("DNS resolution failed: {error}")))?;
        lookup.collect::<Vec<_>>()
    };
    verify_resolved_addresses(&addresses.iter().map(|addr| addr.ip()).collect::<Vec<_>>())?;
    let is_ip_literal = host.parse::<std::net::IpAddr>().is_ok();
    Ok(ValidatedMcpUrl {
        url,
        pinned: (!is_ip_literal).then_some((host, addresses)),
    })
}

fn validate_mcp_url_syntax(raw: &str) -> Result<(Url, Option<(String, u16)>), McpClientError> {
    let url = Url::parse(raw.trim()).map_err(|error| McpClientError::Url(error.to_string()))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(McpClientError::Url(
            "URL must not contain credentials".to_string(),
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| McpClientError::Url("URL has no host".to_string()))?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    let loopback = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1");
    if loopback {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(McpClientError::Url(
                "loopback URL must use http or https".to_string(),
            ));
        }
        return Ok((url, None));
    }
    if let Err(error) = SsrfGuard::new(&url) {
        return Err(McpClientError::Url(error.to_string()));
    }
    let port = url.port_or_known_default().unwrap_or(443);
    Ok((url, Some((host, port))))
}

fn verify_resolved_addresses(addresses: &[std::net::IpAddr]) -> Result<(), McpClientError> {
    if addresses.is_empty() {
        return Err(McpClientError::Url("DNS returned no addresses".to_string()));
    }
    guard_resolved_addresses(addresses).map_err(|error| McpClientError::Url(error.to_string()))?;
    if addresses.iter().any(|ip| is_blocked_ip(*ip)) {
        return Err(McpClientError::Url(
            "resolved address is not publicly routable".to_string(),
        ));
    }
    Ok(())
}

type PendingResponses =
    Arc<std::sync::Mutex<BTreeMap<u64, oneshot::Sender<Result<Value, String>>>>>;

struct PendingGuard {
    pending: PendingResponses,
    id: u64,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.pending.lock() {
            guard.remove(&self.id);
        }
    }
}

/// Connected MCP client with typed discovery and tool-call helpers.
pub struct McpClient {
    config: McpServerConfig,
    transport: ClientTransport,
    tools: Vec<ExternalMcpTool>,
}

enum ClientTransport {
    Stdio(Box<Mutex<StdioTransport>>),
    Http(Mutex<StreamableHttpTransport>),
    Sse(Mutex<SseTransport>),
}

struct StdioTransport {
    child: Child,
    #[cfg(windows)]
    job: Option<fcode_winjob::JobObject>,
    #[allow(dead_code)]
    stdin: tokio::process::ChildStdin,
    reader: BufReader<tokio::process::ChildStdout>,
    next_id: u64,
    closed: bool,
}

struct StreamableHttpTransport {
    client: reqwest::Client,
    url: Url,
    headers: HeaderMap,
    session_id: Option<String>,
    next_id: u64,
}

struct SseTransport {
    client: reqwest::Client,
    post_url: Url,
    headers: HeaderMap,
    pending: PendingResponses,
    next_id: u64,
    task: tokio::task::JoinHandle<()>,
}

struct AbortTaskOnDrop {
    task: Option<tokio::task::JoinHandle<()>>,
}

#[cfg(test)]
tokio::task_local! {
    static SSE_READER_READY: Arc<tokio::sync::Notify>;
}

impl AbortTaskOnDrop {
    fn new(task: tokio::task::JoinHandle<()>) -> Self {
        Self { task: Some(task) }
    }

    fn disarm(mut self) -> tokio::task::JoinHandle<()> {
        self.task
            .take()
            .expect("SSE reader task handle is present until disarmed")
    }
}

impl Drop for AbortTaskOnDrop {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl McpClient {
    /// Connect, initialize, and discover tools from one external server.
    ///
    /// # Errors
    ///
    /// Returns a configuration, URL, transport, protocol, or timeout error.
    pub async fn connect(config: McpServerConfig) -> Result<Self, McpClientError> {
        config.validate_fields()?;
        let timeout = if config.timeout_ms.is_some() {
            config.timeout()
        } else {
            DEFAULT_CONNECT_TIMEOUT
        };
        let transport = match config.transport_kind()? {
            McpTransportKind::Stdio => {
                ClientTransport::Stdio(Box::new(Mutex::new(StdioTransport::spawn(&config)?)))
            }
            McpTransportKind::StreamableHttp => {
                let raw = config.url.as_deref().unwrap_or_default();
                let validated = validate_mcp_url_pinned(raw).await?;
                ClientTransport::Http(Mutex::new(StreamableHttpTransport::new(
                    &config, validated,
                )?))
            }
            McpTransportKind::Sse => {
                let raw = config.url.as_deref().unwrap_or_default();
                let validated = validate_mcp_url_pinned(raw).await?;
                ClientTransport::Sse(Mutex::new(
                    SseTransport::connect(&config, timeout, validated).await?,
                ))
            }
        };
        let mut client = Self {
            config,
            transport,
            tools: Vec::new(),
        };
        tokio::time::timeout(timeout, client.initialize())
            .await
            .map_err(|_| McpClientError::Timeout("initialize".to_string()))??;
        let tools = tokio::time::timeout(timeout, client.list_all_tools())
            .await
            .map_err(|_| McpClientError::Timeout("tools/list".to_string()))??;
        client.tools = tools;
        Ok(client)
    }

    /// Configuration used to connect this server.
    #[must_use]
    pub fn config(&self) -> &McpServerConfig {
        &self.config
    }

    /// Tools discovered during connect.
    #[must_use]
    pub fn tools(&self) -> &[ExternalMcpTool] {
        &self.tools
    }

    async fn initialize(&mut self) -> Result<(), McpClientError> {
        let result = self
            .request_once(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "fcode", "version": fcode_protocol::PROTOCOL_VERSION},
                }),
            )
            .await?;
        if result.get("capabilities").is_none() && result.get("serverInfo").is_none() {
            return Err(McpClientError::Protocol(
                "initialize response omitted serverInfo/capabilities".to_string(),
            ));
        }
        self.notify("notifications/initialized", None).await?;
        Ok(())
    }

    async fn list_all_tools(&mut self) -> Result<Vec<ExternalMcpTool>, McpClientError> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            let result = self.request("tools/list", params).await?;
            for item in result
                .get("tools")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(name) = item.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if name.trim().is_empty() {
                    continue;
                }
                let description = item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let input_schema = item
                    .get("inputSchema")
                    .cloned()
                    .filter(|schema| schema.is_object())
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                if tools.len() >= MAX_DISCOVERED_TOOLS {
                    break;
                }
                tools.push(ExternalMcpTool {
                    name: name.to_string(),
                    description,
                    input_schema,
                });
            }
            cursor = result
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            if cursor.is_none() || tools.len() >= MAX_DISCOVERED_TOOLS {
                break;
            }
        }
        Ok(tools)
    }

    async fn request_once(&mut self, method: &str, params: Value) -> Result<Value, McpClientError> {
        let timeout = self.config.timeout();
        tokio::time::timeout(timeout, self.request_inner(method, params))
            .await
            .map_err(|_| McpClientError::Timeout(method.to_string()))?
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, McpClientError> {
        let first = self.request_once(method, params.clone()).await;
        match first {
            Err(McpClientError::SessionExpired) if method != "initialize" => {
                let timeout = self.config.timeout();
                tokio::time::timeout(timeout, async {
                    self.initialize().await?;
                    self.request_inner(method, params).await
                })
                .await
                .map_err(|_| McpClientError::Timeout(method.to_string()))?
            }
            other => other,
        }
    }

    async fn request_inner(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, McpClientError> {
        match &mut self.transport {
            ClientTransport::Stdio(transport) => {
                transport.lock().await.request(method, params).await
            }
            ClientTransport::Http(transport) => {
                transport.lock().await.request(method, params).await
            }
            ClientTransport::Sse(transport) => transport.lock().await.request(method, params).await,
        }
    }

    async fn notify(&mut self, method: &str, params: Option<Value>) -> Result<(), McpClientError> {
        let timeout = self.config.timeout();
        tokio::time::timeout(timeout, self.notify_inner(method, params))
            .await
            .map_err(|_| McpClientError::Timeout(method.to_string()))?
    }

    async fn notify_inner(
        &mut self,
        method: &str,
        params: Option<Value>,
    ) -> Result<(), McpClientError> {
        match &mut self.transport {
            ClientTransport::Stdio(transport) => {
                transport.lock().await.notify(method, params).await
            }
            ClientTransport::Http(transport) => transport.lock().await.notify(method, params).await,
            ClientTransport::Sse(transport) => transport.lock().await.notify(method, params).await,
        }
    }

    /// Invoke one discovered tool and return its flattened text/JSON result.
    ///
    /// # Errors
    ///
    /// Returns a transport/protocol/timeout error, or the MCP server's own
    /// tool error text when `isError` is true.
    pub async fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
    ) -> Result<String, McpClientError> {
        let result = self
            .request("tools/call", json!({"name": name, "arguments": arguments}))
            .await?;
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let text = flatten_call_result(&result);
        if is_error {
            return Err(McpClientError::Protocol(if text.is_empty() {
                "tool call failed".to_string()
            } else {
                text
            }));
        }
        Ok(text)
    }

    /// Close the underlying transport and terminate child processes.
    pub async fn close(&mut self) {
        match &self.transport {
            ClientTransport::Stdio(transport) => {
                let mut guard = transport.lock().await;
                if !guard.closed {
                    #[cfg(unix)]
                    if let Some(pid) = guard.child.id() {
                        let _ = fcode_winjob::kill_process_group(pid);
                    }
                    #[cfg(windows)]
                    {
                        guard.job = None;
                    }
                    let _ = guard.child.start_kill();
                    let _ = guard.child.wait().await;
                    guard.closed = true;
                }
            }
            ClientTransport::Http(_) => {}
            ClientTransport::Sse(transport) => {
                let guard = transport.lock().await;
                guard.task.abort();
            }
        }
    }
}

fn flatten_call_result(result: &Value) -> String {
    let mut parts = Vec::new();
    for item in result
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match item.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    parts.push(text.to_string());
                }
            }
            Some("resource") => {
                if let Some(text) = item
                    .get("resource")
                    .and_then(|resource| resource.get("text"))
                    .and_then(Value::as_str)
                {
                    parts.push(text.to_string());
                }
            }
            Some("resource_link") => {
                if let Some(uri) = item.get("uri").and_then(Value::as_str) {
                    parts.push(uri.to_string());
                }
            }
            _ => {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    parts.push(text.to_string());
                }
            }
        }
    }
    if parts.is_empty()
        && let Some(structured) = result.get("structuredContent")
    {
        parts.push(serde_json::to_string(structured).unwrap_or_else(|_| "{}".to_string()));
    }
    if parts.is_empty() {
        serde_json::to_string(result).unwrap_or_default()
    } else {
        parts.join("\n")
    }
}

fn rpc_error_from(value: &Value) -> McpClientError {
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("JSON-RPC error");
    let code = value.get("code").and_then(Value::as_i64).unwrap_or(0);
    McpClientError::Protocol(format!("{message} (code {code})"))
}

async fn read_bounded_line(
    reader: &mut BufReader<tokio::process::ChildStdout>,
) -> Result<Option<String>, McpClientError> {
    let mut line = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|error| McpClientError::Transport(format!("read MCP stdout: {error}")))?;
        if available.is_empty() {
            if line.is_empty() {
                return Ok(None);
            }
            break;
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map(|index| index + 1).unwrap_or(available.len());
        if line.len() + take > MAX_MESSAGE_BYTES {
            return Err(McpClientError::Transport(format!(
                "MCP stdout line exceeds {MAX_MESSAGE_BYTES} bytes"
            )));
        }
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            break;
        }
    }
    String::from_utf8(line)
        .map(Some)
        .map_err(|_| McpClientError::Transport("MCP stdout is not valid UTF-8".to_string()))
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        #[cfg(unix)]
        if let Some(pid) = self.child.id() {
            let _ = fcode_winjob::kill_process_group(pid);
        }
        #[cfg(windows)]
        {
            self.job = None;
        }
        let _ = self.child.start_kill();
    }
}

impl StdioTransport {
    fn spawn(config: &McpServerConfig) -> Result<Self, McpClientError> {
        let mut command = Command::new(&config.command);
        command
            .args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .env_clear();
        if let Some(cwd) = config.canonical_cwd()? {
            command.current_dir(cwd);
        }
        #[cfg(unix)]
        command.process_group(0);
        for key in [
            "PATH",
            "HOME",
            "USERPROFILE",
            "SYSTEMROOT",
            "PATHEXT",
            "APPDATA",
            "LOCALAPPDATA",
            "TMP",
            "TEMP",
            "TMPDIR",
        ] {
            if let Ok(value) = std::env::var(key) {
                command.env(key, value);
            }
        }
        for (key, value) in &config.env {
            command.env(key, value);
        }
        let mut child = command
            .spawn()
            .map_err(|error| McpClientError::Transport(format!("spawn MCP server: {error}")))?;
        #[cfg(windows)]
        let job = {
            let job = fcode_winjob::JobObject::create().map_err(|error| {
                McpClientError::Transport(format!("create Windows job object: {error}"))
            })?;
            if let Some(handle) = child.raw_handle() {
                job.assign(handle).map_err(|error| {
                    McpClientError::Transport(format!("assign MCP child to job object: {error}"))
                })?;
            }
            Some(job)
        };
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpClientError::Transport("MCP stdin unavailable".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpClientError::Transport("MCP stdout unavailable".to_string()))?;
        Ok(Self {
            child,
            #[cfg(windows)]
            job,
            stdin,
            reader: BufReader::new(stdout),
            next_id: 1,
            closed: false,
        })
    }

    async fn send_line(&mut self, message: &Value) -> Result<(), McpClientError> {
        let mut text = serde_json::to_string(message)
            .map_err(|error| McpClientError::Transport(error.to_string()))?;
        text.push('\n');
        self.stdin
            .write_all(text.as_bytes())
            .await
            .map_err(|error| McpClientError::Transport(format!("write MCP stdin: {error}")))?;
        self.stdin
            .flush()
            .await
            .map_err(|error| McpClientError::Transport(format!("flush MCP stdin: {error}")))
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, McpClientError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.send_line(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .await?;
        loop {
            let Some(line) = read_bounded_line(&mut self.reader).await? else {
                return Err(McpClientError::Transport(
                    "MCP server closed stdout".to_string(),
                ));
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(message) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(error) = message.get("error") {
                return Err(rpc_error_from(error));
            }
            return Ok(message.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    async fn notify(&mut self, method: &str, params: Option<Value>) -> Result<(), McpClientError> {
        let mut message = json!({"jsonrpc": "2.0", "method": method});
        if let Some(params) = params {
            message["params"] = params;
        }
        self.send_line(&message).await
    }
}

fn http_client(
    pinned: Option<&(String, Vec<SocketAddr>)>,
) -> Result<reqwest::Client, McpClientError> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10));
    if let Some((host, addresses)) = pinned {
        builder = builder.resolve_to_addrs(host, addresses);
    }
    builder
        .build()
        .map_err(|error| McpClientError::Transport(error.to_string()))
}

fn build_headers(config: &McpServerConfig, accept_sse: bool) -> Result<HeaderMap, McpClientError> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        ACCEPT,
        HeaderValue::from_static(if accept_sse {
            "application/json, text/event-stream"
        } else {
            "application/json"
        }),
    );
    for (name, value) in &config.headers {
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| McpClientError::Config(format!("invalid header `{name}`: {error}")))?;
        let header_value = HeaderValue::from_str(value)
            .map_err(|error| McpClientError::Config(format!("invalid header value: {error}")))?;
        headers.insert(header_name, header_value);
    }
    if let Some(token) = config.bearer_token.as_deref().filter(|t| !t.is_empty()) {
        let value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|error| McpClientError::Config(error.to_string()))?;
        headers.insert(reqwest::header::AUTHORIZATION, value);
    }
    Ok(headers)
}

impl StreamableHttpTransport {
    fn new(config: &McpServerConfig, validated: ValidatedMcpUrl) -> Result<Self, McpClientError> {
        Ok(Self {
            client: http_client(validated.pinned.as_ref())?,
            url: validated.url,
            headers: build_headers(config, true)?,
            session_id: None,
            next_id: 1,
        })
    }

    async fn post(
        &mut self,
        message: &Value,
        expect_response: bool,
    ) -> Result<Option<Value>, McpClientError> {
        let mut request = self
            .client
            .post(self.url.clone())
            .headers(self.headers.clone());
        if let Some(session) = &self.session_id {
            request = request.header("mcp-session-id", session);
        }
        request = request.body(
            serde_json::to_vec(message)
                .map_err(|error| McpClientError::Transport(error.to_string()))?,
        );
        let mut response = request
            .send()
            .await
            .map_err(|error| McpClientError::Transport(error.to_string()))?;
        let status = response.status();
        if status.as_u16() == 404 && self.session_id.is_some() {
            self.session_id = None;
            return Err(McpClientError::SessionExpired);
        }
        if let Some(session) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
        {
            self.session_id = Some(session.to_string());
        }
        if !status.is_success() && status.as_u16() != 202 {
            return Err(McpClientError::Transport(format!(
                "HTTP MCP server returned HTTP {}",
                status.as_u16()
            )));
        }
        if !expect_response || status.as_u16() == 202 {
            return Ok(None);
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if content_type.contains("text/event-stream") {
            let expected_id = message.get("id").cloned();
            let mut response = response;
            let mut buffer = String::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| McpClientError::Transport(error.to_string()))?
            {
                if buffer.len() + chunk.len() > MAX_MESSAGE_BYTES {
                    return Err(McpClientError::Transport(format!(
                        "HTTP MCP response frame exceeds {MAX_MESSAGE_BYTES} bytes"
                    )));
                }
                buffer.push_str(&String::from_utf8_lossy(&chunk));
                while let Some(index) = buffer.find("\n\n") {
                    let frame = buffer[..index].to_string();
                    buffer.drain(..index + 2);
                    if let Some(value) = parse_sse_data_frame(&frame)
                        && expected_id
                            .as_ref()
                            .is_some_and(|id| value.get("id") == Some(id))
                    {
                        return finish_rpc_response(value).map(Some);
                    }
                }
            }
            return Err(McpClientError::Protocol(
                "SSE response ended without a matching JSON-RPC response".to_string(),
            ));
        }
        let body = read_http_body_bounded(&mut response).await?;
        if body.is_empty() {
            return Ok(None);
        }
        let value: Value = serde_json::from_slice(&body).map_err(|error| {
            McpClientError::Protocol(format!("invalid JSON-RPC response: {error}"))
        })?;
        finish_rpc_response(value).map(Some)
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, McpClientError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.post(&message, true)
            .await?
            .ok_or_else(|| McpClientError::Protocol("empty MCP response".to_string()))
    }

    async fn notify(&mut self, method: &str, params: Option<Value>) -> Result<(), McpClientError> {
        let mut message = json!({"jsonrpc": "2.0", "method": method});
        if let Some(params) = params {
            message["params"] = params;
        }
        self.post(&message, false).await.map(|_| ())
    }
}

async fn read_http_body_bounded(
    response: &mut reqwest::Response,
) -> Result<Vec<u8>, McpClientError> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| McpClientError::Transport(error.to_string()))?
    {
        if body.len() + chunk.len() > MAX_MESSAGE_BYTES {
            return Err(McpClientError::Transport(format!(
                "HTTP MCP response body exceeds {MAX_MESSAGE_BYTES} bytes"
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

fn finish_rpc_response(value: Value) -> Result<Value, McpClientError> {
    if let Some(error) = value.get("error") {
        return Err(rpc_error_from(error));
    }
    Ok(value.get("result").cloned().unwrap_or(Value::Null))
}

fn parse_sse_data_frame(frame: &str) -> Option<Value> {
    let mut event = None;
    let mut data = Vec::new();
    for line in frame.lines() {
        if let Some(rest) = line.strip_prefix("event:") {
            event = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.trim_start().to_string());
        }
    }
    if data.is_empty() {
        return None;
    }
    let payload = data.join("\n");
    let value: Value = serde_json::from_str(&payload).ok()?;
    if event.as_deref() == Some("endpoint") {
        return Some(value);
    }
    Some(value)
}

impl Drop for SseTransport {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl SseTransport {
    async fn connect(
        config: &McpServerConfig,
        timeout: Duration,
        validated: ValidatedMcpUrl,
    ) -> Result<Self, McpClientError> {
        let client = http_client(validated.pinned.as_ref())?;
        let url = validated.url;
        let headers = build_headers(config, false)?;
        let response = client
            .get(url.clone())
            .header(ACCEPT, "text/event-stream")
            .headers(headers.clone())
            .send();
        let response = tokio::time::timeout(timeout, response)
            .await
            .map_err(|_| McpClientError::Timeout("SSE connect".to_string()))?
            .map_err(|error| McpClientError::Transport(error.to_string()))?;
        if !response.status().is_success() {
            return Err(McpClientError::Transport(format!(
                "SSE MCP server returned HTTP {}",
                response.status().as_u16()
            )));
        }
        let (endpoint_tx, endpoint_rx) = oneshot::channel::<Result<Url, String>>();
        let (message_tx, mut message_rx) = mpsc::unbounded_channel::<Result<Value, String>>();
        let pending: PendingResponses = Arc::new(std::sync::Mutex::new(BTreeMap::new()));
        let pending_task = Arc::clone(&pending);
        let base_url = url.clone();
        let task = tokio::spawn(async move {
            let mut endpoint_tx = Some(endpoint_tx);
            let mut response = response;
            let mut buffer = String::new();
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        if buffer.len() + chunk.len() > MAX_MESSAGE_BYTES {
                            let _ = message_tx
                                .send(Err(format!("SSE frame exceeds {MAX_MESSAGE_BYTES} bytes")));
                            break;
                        }
                        buffer.push_str(&String::from_utf8_lossy(&chunk));
                        while let Some(index) = buffer.find("\n\n") {
                            let frame = buffer[..index].to_string();
                            buffer.drain(..index + 2);
                            let mut event = None;
                            let mut data_lines = Vec::new();
                            for line in frame.lines() {
                                if let Some(rest) = line.strip_prefix("event:") {
                                    event = Some(rest.trim().to_string());
                                } else if let Some(rest) = line.strip_prefix("data:") {
                                    data_lines.push(rest.trim_start().to_string());
                                }
                            }
                            if data_lines.is_empty() {
                                continue;
                            }
                            let payload = data_lines.join("\n");
                            if event.as_deref() == Some("endpoint") {
                                let resolved =
                                    Url::parse(&payload).or_else(|_| base_url.join(&payload));
                                if let Some(tx) = endpoint_tx.take() {
                                    let _ = tx.send(resolved.map_err(|e| e.to_string()));
                                }
                                continue;
                            }
                            if let Ok(value) = serde_json::from_str::<Value>(&payload) {
                                let id = value.get("id").and_then(Value::as_u64);
                                if let Some(id) = id {
                                    let sender = pending_task
                                        .lock()
                                        .ok()
                                        .and_then(|mut guard| guard.remove(&id));
                                    if let Some(sender) = sender {
                                        let _ = sender.send(Ok(finish_rpc_result(&value)));
                                    }
                                } else {
                                    let _ = message_tx.send(Ok(value));
                                }
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = message_tx.send(Err(error.to_string()));
                        break;
                    }
                }
            }
            let pending_entries = pending_task
                .lock()
                .map(|mut guard| std::mem::take(&mut *guard))
                .unwrap_or_default();
            for (_, sender) in pending_entries {
                let _ = sender.send(Err("SSE stream closed".to_string()));
            }
            let _ = message_tx.send(Err("SSE stream closed".to_string()));
        });
        // Cancelling `McpClient::connect` drops this future without running
        // cleanup in the task itself, so the guard aborts the reader on every
        // early return and on cancellation until `SseTransport` owns it.
        let task_guard = AbortTaskOnDrop::new(task);
        #[cfg(test)]
        let _ = SSE_READER_READY.try_with(|ready| ready.notify_one());
        let endpoint = match tokio::time::timeout(timeout, endpoint_rx).await {
            Ok(Ok(Ok(endpoint))) => endpoint,
            Ok(Ok(Err(error))) => {
                return Err(McpClientError::Transport(error));
            }
            Ok(Err(_)) => {
                return Err(McpClientError::Transport(
                    "SSE stream closed before endpoint".to_string(),
                ));
            }
            Err(_) => {
                return Err(McpClientError::Timeout("SSE endpoint event".to_string()));
            }
        };
        let endpoint = match validate_mcp_url_syntax(endpoint.as_ref()) {
            Ok((endpoint, _)) => endpoint,
            Err(error) => {
                return Err(error);
            }
        };
        if !same_origin(&url, &endpoint) {
            return Err(McpClientError::Url(
                "SSE message endpoint must share the original server origin".to_string(),
            ));
        }
        // Drain control channel for the lifetime of the task without buffering.
        tokio::spawn(async move { while message_rx.recv().await.is_some() {} });
        let task = task_guard.disarm();
        Ok(Self {
            client,
            post_url: endpoint,
            headers,
            pending,
            next_id: 1,
            task,
        })
    }

    async fn post_message(&self, message: &Value) -> Result<(), McpClientError> {
        let response = self
            .client
            .post(self.post_url.clone())
            .headers(self.headers.clone())
            .body(
                serde_json::to_vec(message)
                    .map_err(|error| McpClientError::Transport(error.to_string()))?,
            )
            .send()
            .await
            .map_err(|error| McpClientError::Transport(error.to_string()))?;
        if !response.status().is_success() && response.status().as_u16() != 202 {
            return Err(McpClientError::Transport(format!(
                "SSE MCP message endpoint returned HTTP {}",
                response.status().as_u16()
            )));
        }
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, McpClientError> {
        if self.task.is_finished() {
            return Err(McpClientError::Transport("SSE stream closed".to_string()));
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let (tx, rx) = oneshot::channel();
        if let Ok(mut pending) = self.pending.lock() {
            pending.insert(id, tx);
        }
        let _guard = PendingGuard {
            pending: Arc::clone(&self.pending),
            id,
        };
        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.post_message(&message).await?;
        match rx.await {
            Ok(Ok(result)) => {
                if let Some(error) = result.get("error") {
                    Err(rpc_error_from(error))
                } else {
                    Ok(result.get("result").cloned().unwrap_or(Value::Null))
                }
            }
            Ok(Err(error)) => Err(McpClientError::Transport(error)),
            Err(_) => Err(McpClientError::Transport(
                "SSE stream closed while waiting for response".to_string(),
            )),
        }
    }

    async fn notify(&mut self, method: &str, params: Option<Value>) -> Result<(), McpClientError> {
        let mut message = json!({"jsonrpc": "2.0", "method": method});
        if let Some(params) = params {
            message["params"] = params;
        }
        self.post_message(&message).await
    }
}

fn finish_rpc_result(value: &Value) -> Value {
    value.clone()
}

/// Fast health probe for one MCP config: connect, list tools, disconnect.
///
/// # Errors
///
/// Returns the connect or discovery failure.
pub async fn probe_server(config: McpServerConfig) -> Result<Vec<ExternalMcpTool>, McpClientError> {
    let mut client = McpClient::connect(config).await?;
    let tools = client.tools().to_vec();
    client.close().await;
    Ok(tools)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn transport_parsing_accepts_wire_aliases() {
        assert_eq!(
            McpTransportKind::parse("streamable_http").expect("ok"),
            McpTransportKind::StreamableHttp
        );
        assert_eq!(
            McpTransportKind::parse("streamable-http").expect("ok"),
            McpTransportKind::StreamableHttp
        );
        assert_eq!(
            McpTransportKind::parse("http").expect("ok"),
            McpTransportKind::StreamableHttp
        );
        assert_eq!(
            McpTransportKind::parse("sse").expect("ok"),
            McpTransportKind::Sse
        );
        assert!(McpTransportKind::parse("grpc").is_err());
    }

    #[test]
    fn url_guard_allows_explicit_loopback_and_blocks_metadata() {
        validate_mcp_url("http://127.0.0.1:3000/mcp").expect("loopback allowed");
        validate_mcp_url("http://localhost:3000/mcp").expect("localhost allowed");
        assert!(validate_mcp_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_mcp_url("http://10.0.0.1/mcp").is_err());
        assert!(validate_mcp_url("https://metadata.google.internal/mcp").is_err());
        assert!(validate_mcp_url("http://example.com/mcp").is_err());
        assert!(validate_mcp_url("https://user:pass@example.com/mcp").is_err());
    }

    #[test]
    fn config_debug_redacts_bearer_and_header_secrets() {
        let mut config = test_config("streamable_http", "http://127.0.0.1:3000/mcp".to_string());
        config.bearer_token = Some("tk-super-secret".to_string());
        config
            .headers
            .insert("Authorization".to_string(), "Basic hidden".to_string());
        let debug = format!("{config:?}");
        assert!(!debug.contains("tk-super-secret"));
        assert!(!debug.contains("Basic hidden"));
        assert!(debug.contains("has_bearer_token"));
    }

    #[test]
    fn stdio_cwd_is_validated_and_backwards_compatible() {
        let mut config = test_config("stdio", String::new());
        config.command = "fcode-mcp".to_string();
        assert!(config.validate_fields().is_ok());
        let serialized = serde_json::to_value(&config).expect("serialize");
        assert!(serialized.get("cwd").is_none());
        let legacy: McpServerConfig = serde_json::from_value(serde_json::json!({
            "name": "legacy",
            "command": "fcode-mcp"
        }))
        .expect("legacy config");
        assert!(legacy.cwd.is_none());

        let dir = tempfile::tempdir().expect("tempdir");
        config.cwd = Some(dir.path().to_string_lossy().to_string());
        assert!(config.validate_fields().is_ok());
        assert!(
            config
                .canonical_cwd()
                .expect("canonical cwd")
                .is_some_and(|path| path.is_dir())
        );

        config.cwd = Some(format!("{}\0bad", dir.path().display()));
        assert!(config.validate_fields().is_err());
        config.cwd = Some(dir.path().join("missing").to_string_lossy().to_string());
        assert!(config.validate_fields().is_err());
    }

    #[test]
    fn timeout_bounds_are_validated() {
        let mut config = test_config("streamable_http", "http://127.0.0.1:3000/mcp".to_string());
        config.timeout_ms = Some(0);
        assert!(config.validate_fields().is_err());
        config.timeout_ms = Some(MAX_SERVER_TIMEOUT_MS + 1);
        assert!(config.validate_fields().is_err());
        config.timeout_ms = Some(MIN_SERVER_TIMEOUT_MS);
        assert!(config.validate_fields().is_ok());
        config.timeout_ms = Some(MAX_SERVER_TIMEOUT_MS);
        assert!(config.validate_fields().is_ok());
    }

    #[tokio::test]
    async fn async_url_validation_allows_loopback_and_blocks_metadata() {
        validate_mcp_url_async("http://127.0.0.1:3000/mcp")
            .await
            .expect("loopback allowed");
        assert!(
            validate_mcp_url_async("http://169.254.169.254/latest/meta-data")
                .await
                .is_err()
        );
    }

    fn test_config(kind: &str, url: String) -> McpServerConfig {
        McpServerConfig {
            name: "local-test".to_string(),
            transport: kind.to_string(),
            command: String::new(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            url: Some(url),
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: Some(5_000),
            enabled: true,
            trusted: None,
            disabled_tools: Vec::new(),
        }
    }

    async fn read_request(socket: &mut tokio::net::TcpStream) -> Value {
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = socket.read(&mut buf).await.expect("read");
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..pos]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if data.len() >= pos + 4 + length {
                    let body = &data[pos + 4..pos + 4 + length];
                    return serde_json::from_slice(body).unwrap_or(Value::Null);
                }
            }
        }
        Value::Null
    }

    async fn write_json_response(socket: &mut tokio::net::TcpStream, body: &Value) {
        let payload = body.to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        );
        let _ = socket.write_all(response.as_bytes()).await;
    }

    #[tokio::test]
    async fn streamable_http_connects_lists_and_calls_tools() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let request = read_request(&mut socket).await;
                let method = request["method"].as_str().unwrap_or("");
                match method {
                    "initialize" => write_json_response(
                        &mut socket,
                        &json!({"jsonrpc":"2.0","id":request["id"],"result":{"protocolVersion":"2025-06-18","serverInfo":{"name":"demo"},"capabilities":{"tools":{}}}}),
                    )
                    .await,
                    "notifications/initialized" => {
                        let response = "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(response.as_bytes()).await;
                    }
                    "tools/list" => write_json_response(
                        &mut socket,
                        &json!({"jsonrpc":"2.0","id":request["id"],"result":{"tools":[{"name":"echo","description":"Echo text","inputSchema":{"type":"object","properties":{"text":{"type":"string"}}}}]}}),
                    )
                    .await,
                    "tools/call" => write_json_response(
                        &mut socket,
                        &json!({"jsonrpc":"2.0","id":request["id"],"result":{"content":[{"type":"text","text":"hi from mcp"}]}}),
                    )
                    .await,
                    _ => {}
                }
            }
        });
        let mut client = McpClient::connect(test_config(
            "streamable_http",
            format!("http://127.0.0.1:{port}/mcp"),
        ))
        .await
        .expect("connect");
        assert_eq!(client.tools().len(), 1);
        assert_eq!(client.tools()[0].name, "echo");
        let output = client
            .call_tool("echo", json!({"text":"hi"}))
            .await
            .expect("call");
        assert_eq!(output, "hi from mcp");
        client.close().await;
        server.await.expect("server task");
    }

    #[tokio::test]
    async fn sse_reader_task_aborts_when_connect_future_is_dropped() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await;
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\n\r\n",
                )
                .await
                .expect("write headers");
            let (mut reader, mut writer) = socket.into_split();
            let frame = "data: {\"jsonrpc\":\"2.0\",\"method\":\"ping\"}\n\n";
            let chunk = format!("{:x}\r\n{frame}\r\n", frame.len());
            let closed = async {
                let mut buffer = [0u8; 64];
                loop {
                    match reader.read(&mut buffer).await {
                        Ok(0) | Err(_) => return true,
                        Ok(_) => {}
                    }
                }
            };
            let keep_streaming = async {
                loop {
                    if writer.write_all(chunk.as_bytes()).await.is_err() {
                        return true;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            tokio::select! {
                _ = closed => true,
                _ = keep_streaming => true,
                () = tokio::time::sleep(Duration::from_secs(3)) => false,
            }
        });
        let reader_ready = Arc::new(tokio::sync::Notify::new());
        let reader_ready_task = Arc::clone(&reader_ready);
        let connect = tokio::spawn(async move {
            SSE_READER_READY
                .scope(
                    reader_ready_task,
                    McpClient::connect(test_config("sse", format!("http://127.0.0.1:{port}/sse"))),
                )
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), reader_ready.notified())
            .await
            .expect("SSE reader task must be created before cancellation");
        connect.abort();
        let _ = connect.await;
        assert!(
            server.await.expect("server task"),
            "SSE reader task must be aborted when the connect future is dropped"
        );
    }
}
