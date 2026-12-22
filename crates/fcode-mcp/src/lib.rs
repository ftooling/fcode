// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Native MCP server for fcode repository tools.
//!
//! The server speaks MCP `2026-07-28` through [`rmcp`](https://crates.io/crates/rmcp)
//! and runs over three transports:
//!
//! - stdio for editor/agent processes (`fcode-mcp` binary),
//! - in-process [`tokio::io::DuplexStream`] pairs for daemon integration and
//!   deterministic tests,
//! - any `AsyncRead + AsyncWrite` pair through [`rmcp::ServiceExt`].
//!
//! Every tool call passes through [`fcode_tools::Policy`], so paths are
//! canonicalized and constrained to the workspace root even when the server is
//! embedded inside the daemon.

pub mod bridge;
pub mod client;
pub mod error;
pub mod presets;
pub mod registry;
pub mod ssrf;
pub mod tools;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

pub use bridge::{
    BRIDGE_PROTOCOL, BridgeCapability, BridgeManifest, BridgeStatus, BridgeTransport,
    load_manifest, planned_bridges,
};
pub use client::{
    DEFAULT_CALL_TIMEOUT, DEFAULT_CONNECT_TIMEOUT, ExternalMcpTool, MCP_PROTOCOL_VERSION,
    McpClient, McpClientError, McpServerConfig, McpTransportKind, probe_server, validate_mcp_url,
};
pub use error::McpServerError;
pub use presets::Preset;
pub use registry::{SCHEMA_LOCK_JSON, SchemaLockFile, schema_sha256};
pub use rmcp::model::Tool;
pub use rmcp::service::{QuitReason, RunningService};
pub use rmcp::{RoleClient, RoleServer};
pub use ssrf::{
    SsrfError, SsrfGuard, guard_resolved_addresses, is_blocked_ip, validate_resource_metadata,
};
pub use tools::{
    DOCS_TOOL, DocsInput, EDIT_TOOL, EditArgs, EditInput, POLICY_TOOL, PolicyInput, READ_TOOL,
    ReadInput, SEARCH_TOOL, SearchInput, TOOL_SEARCH, ToolContext, ToolKind, ToolSpec,
    WORKTREE_CREATE_TOOL, WORKTREE_LIST_TOOL, WORKTREE_REMOVE_TOOL, tool_specs,
};

use rmcp::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ErrorCode, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, ServiceExt};
use serde_json::{Map, Value};

/// Server implementation identity name.
pub const SERVER_NAME: &str = "fcode-mcp";
/// Instructions advertised during `initialize`.
pub const SERVER_INSTRUCTIONS: &str = "Repository tools for fcode. Read files as \
LINE#HASH anchors, apply atomic anchored edits, run gitignore-aware fuzzy search, and \
verify workspace policy. Every path must stay inside the session workspace.";

/// fcode MCP server state.
pub struct FcodeMcpServer {
    context: ToolContext,
    specs: Arc<Vec<ToolSpec>>,
}

impl Clone for FcodeMcpServer {
    /// Clone the immutable workspace state for a new MCP session.
    ///
    /// Deferred-tool unlocks are deliberately session-local: a cloned server
    /// starts with only the core tools advertised, so one editor cannot widen
    /// another editor's tool surface.
    fn clone(&self) -> Self {
        let mut context = self.context.clone();
        context.unlocked = Arc::new(Mutex::new(HashSet::new()));
        Self {
            context,
            specs: Arc::clone(&self.specs),
        }
    }
}

impl std::fmt::Debug for FcodeMcpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FcodeMcpServer")
            .field("root", &self.context.policy.root())
            .field("tools", &self.specs.len())
            .finish()
    }
}

impl FcodeMcpServer {
    /// Build a server rooted at `root` with writes enabled.
    ///
    /// # Errors
    ///
    /// Returns an error when the workspace root cannot be canonicalized.
    pub fn new(root: impl AsRef<std::path::Path>) -> Result<Self, McpServerError> {
        Ok(Self::from_context(ToolContext::new(root, true)?))
    }

    /// Build a server from an existing tool context.
    #[must_use]
    pub fn from_context(context: ToolContext) -> Self {
        Self::from_context_with_specs(context, tool_specs())
    }

    /// Build a server with an explicit spec subset.
    #[must_use]
    pub fn from_context_with_specs(mut context: ToolContext, specs: Vec<ToolSpec>) -> Self {
        let specs = Arc::new(specs);
        let unlocked = Arc::new(Mutex::new(HashSet::new()));
        let catalog = registry::catalog(&specs);
        context = context.with_catalog(catalog, Arc::clone(&unlocked));
        Self { context, specs }
    }

    /// Build one credential-free native preset rooted at `root`.
    ///
    /// # Errors
    ///
    /// Returns an error when the workspace root cannot be canonicalized.
    pub fn preset(
        root: impl AsRef<std::path::Path>,
        preset: Preset,
    ) -> Result<Self, McpServerError> {
        let context = ToolContext::new(root, true)?;
        let specs = tool_specs()
            .into_iter()
            .filter(|spec| tools::preset_allows(preset, spec.name))
            .collect();
        Ok(Self::from_context_with_specs(context, specs))
    }

    /// Disable mutating tools for this server.
    ///
    /// The edit tool still exists in `tools/list` but every call is rejected by
    /// the policy gate; callers that need to hide it can remove the spec.
    #[must_use]
    pub fn read_only(self) -> Self {
        let mut context = self.context;
        let policy = (*context.policy).clone().with_write(false);
        context.policy = Arc::new(policy);
        context.write_enabled = false;
        Self {
            context,
            specs: self.specs,
        }
    }

    /// Workspace root served by this instance.
    #[must_use]
    pub fn root(&self) -> &std::path::Path {
        self.context.policy.root()
    }

    /// Tool names in registration order.
    #[must_use]
    pub fn tool_names(&self) -> Vec<&'static str> {
        self.specs.iter().map(|spec| spec.name).collect()
    }

    /// Unlock a deferred tool for this session.
    ///
    /// # Errors
    ///
    /// Returns [`McpServerError::UnknownTool`] for a name outside the catalog.
    pub fn unlock_tool(&self, name: &str) -> Result<(), McpServerError> {
        let spec = self.spec(name)?;
        if !spec.kind.is_deferred() {
            return Ok(());
        }
        self.context
            .unlocked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(spec.name);
        Ok(())
    }

    /// Whether a deferred tool is currently visible to clients.
    #[must_use]
    pub fn is_unlocked(&self, name: &str) -> bool {
        self.context
            .unlocked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(name)
    }

    /// Convert a spec into the MCP wire representation.
    #[must_use]
    pub fn definition(spec: &ToolSpec) -> Tool {
        let annotations = ToolAnnotations::with_title(spec.name)
            .read_only(spec.read_only)
            .destructive(!spec.read_only)
            .idempotent(false)
            .open_world(false);
        let mut tool = Tool::new(spec.name, spec.description, Arc::clone(&spec.schema));
        tool.title = Some(spec.name.to_string());
        tool.annotations = Some(annotations);
        tool
    }

    /// Warn when configuration prevents the documented tool set from working.
    ///
    /// # Errors
    ///
    /// Returns an error when a registered tool schema fails validation.
    pub fn validate(&self) -> Result<(), McpServerError> {
        for spec in self.specs.iter() {
            if spec.name.trim().is_empty() {
                return Err(McpServerError::Registry(
                    "tool names must not be empty".to_string(),
                ));
            }
            if spec.schema.get("type").and_then(Value::as_str) != Some("object") {
                return Err(McpServerError::Registry(format!(
                    "tool `{}` schema root must be `type: object`",
                    spec.name
                )));
            }
        }
        let lock = SchemaLockFile::embedded()?;
        registry::validate_schema_lock_subset(&self.specs, &lock)
    }

    fn spec(&self, name: &str) -> Result<&ToolSpec, McpServerError> {
        self.specs
            .iter()
            .find(|spec| spec.name == name)
            .ok_or_else(|| McpServerError::UnknownTool(name.to_string()))
    }
}

impl ServerHandler for FcodeMcpServer {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().build();
        let server_info = Implementation::new(SERVER_NAME, fcode_protocol::PROTOCOL_VERSION);
        ServerConfig::new(capabilities)
            .with_server_info(server_info)
            .with_instructions(SERVER_INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let unlocked = self
            .context
            .unlocked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tools = self
            .specs
            .iter()
            .filter(|spec| spec.kind == ToolKind::Core || unlocked.contains(spec.name))
            .map(Self::definition)
            .collect();
        drop(unlocked);
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let spec = self.spec(&request.name).map_err(|error| match error {
            McpServerError::UnknownTool(name) => McpError::new(
                ErrorCode::METHOD_NOT_FOUND,
                format!("unknown tool `{name}`"),
                None,
            ),
            other => McpError::internal_error(other.to_string(), None),
        })?;
        let arguments = request
            .arguments
            .map(Value::Object)
            .unwrap_or_else(|| Value::Object(Map::new()));
        if spec.kind.is_deferred() && !self.is_unlocked(spec.name) {
            return Ok(CallToolResult::structured_error(serde_json::json!({
                "error": "tool is deferred; call fcode_tool_search first",
                "tool": spec.name,
            }))
            .into());
        }
        let handler = spec.handler;
        let tool = spec.name;
        let context = self.context.clone();
        // Every tool performs synchronous filesystem work. Keep it off the
        // Tokio worker threads so a large search or hash pass cannot stall the
        // MCP control plane.
        let result = tokio::task::spawn_blocking(move || handler(&context, arguments))
            .await
            .map_err(|error| {
                McpError::internal_error(format!("tool task failed: {error}"), None)
            })?;
        match result {
            Ok(value) => Ok(CallToolResult::structured(value).into()),
            Err(McpServerError::UnknownTool(_)) => Err(McpError::new(
                ErrorCode::METHOD_NOT_FOUND,
                format!("unknown tool `{}`", request.name),
                None,
            )),
            Err(error) => Ok(CallToolResult::structured_error(serde_json::json!({
                "error": error.to_string(),
                "tool": tool,
            }))
            .into()),
        }
    }
}

/// Serve MCP over the process's stdin/stdout until the peer closes the pipe.
///
/// # Errors
///
/// Returns an error when the transport cannot be initialized or the task exits
/// abnormally.
pub async fn serve_stdio(server: FcodeMcpServer) -> Result<QuitReason, McpServerError> {
    server.validate()?;
    let running = server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|error| McpServerError::Transport(error.to_string()))?;
    running
        .waiting()
        .await
        .map_err(|error| McpServerError::Transport(error.to_string()))
}

/// Start a server on one half of an in-process duplex pair and return a ready
/// MCP client attached to the other half.
///
/// The returned [`RunningService`] is a fully initialized MCP client; call
/// `client.list_tools(None)` / `client.call_tool(..)` to exercise the server.
/// The join handle owns the server task and resolves when the client closes.
///
/// # Errors
///
/// Returns an error when the server fails validation or the client handshake
/// fails.
pub async fn connect_in_process(
    server: FcodeMcpServer,
    capacity: usize,
) -> Result<(RunningService<RoleClient, ()>, tokio::task::JoinHandle<()>), McpServerError> {
    server.validate()?;
    if capacity == 0 {
        return Err(McpServerError::Registry(
            "duplex capacity must be greater than zero".to_string(),
        ));
    }
    let (server_io, client_io) = tokio::io::duplex(capacity);
    let server_task = tokio::spawn(async move {
        match server.serve(server_io).await {
            Ok(running) => {
                if let Err(error) = running.waiting().await {
                    eprintln!("fcode-mcp: server task ended: {error}");
                }
            }
            Err(error) => eprintln!("fcode-mcp: initialization failed: {error}"),
        }
    });
    let client = ().serve(client_io).await.map_err(|error| {
        McpServerError::Transport(format!("in-process client handshake failed: {error}"))
    })?;
    Ok((client, server_task))
}

/// Package identifier for this crate.
pub const CRATE_NAME: &str = "fcode-mcp";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_core_tool_has_an_object_schema() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = FcodeMcpServer::new(dir.path()).expect("server");
        server.validate().expect("valid registry");
        assert_eq!(
            server.tool_names(),
            vec![
                READ_TOOL,
                EDIT_TOOL,
                SEARCH_TOOL,
                POLICY_TOOL,
                TOOL_SEARCH,
                WORKTREE_CREATE_TOOL,
                WORKTREE_LIST_TOOL,
                WORKTREE_REMOVE_TOOL,
                tools::GIT_STATUS_TOOL,
                tools::GIT_DIFF_TOOL,
                tools::MEMORY_PUT_TOOL,
                tools::MEMORY_SEARCH_TOOL,
                tools::WEB_FETCH_TOOL,
                tools::DIAGNOSTICS_TOOL,
                tools::DOCS_TOOL,
            ]
        );
        for spec in server.specs.iter() {
            let tool = FcodeMcpServer::definition(spec);
            assert_eq!(
                tool.input_schema.get("type").and_then(Value::as_str),
                Some("object")
            );
            assert!(tool.description.is_some());
        }
    }
}
