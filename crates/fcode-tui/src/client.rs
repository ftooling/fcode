// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Async daemon client and poller for the TUI.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// Daemon HTTP client.
#[derive(Clone)]
pub struct DaemonClient {
    /// Base URL.
    pub base: String,
    http: reqwest::Client,
}

impl DaemonClient {
    /// Build a client for a loopback daemon.
    ///
    /// # Errors
    ///
    /// Returns a client-build error.
    pub fn new(base: impl Into<String>) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            base: base.into(),
            http,
        })
    }

    pub async fn get(&self, path: &str) -> Result<Value, String> {
        let response = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        decode(response).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .json(&body)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        decode(response).await
    }

    async fn patch(&self, path: &str, body: Value) -> Result<Value, String> {
        let response = self
            .http
            .patch(format!("{}{path}", self.base))
            .json(&body)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        decode(response).await
    }

    async fn delete(&self, path: &str) -> Result<Value, String> {
        let response = self
            .http
            .delete(format!("{}{path}", self.base))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        decode(response).await
    }

    /// Health probe.
    pub async fn health(&self) -> Result<Value, String> {
        self.get("/healthz").await
    }

    /// Providers.
    pub async fn providers(&self) -> Result<Value, String> {
        self.get("/api/v1/providers").await
    }

    /// Search the full provider catalog through the daemon.
    pub async fn providers_catalog(&self, query: &str) -> Result<Value, String> {
        if query.trim().is_empty() {
            self.get("/api/v1/providers/catalog").await
        } else {
            self.get(&format!(
                "/api/v1/providers/catalog?q={}",
                urlencode(query.trim())
            ))
            .await
        }
    }

    /// Probe loopback local model servers.
    pub async fn providers_local_probe(&self) -> Result<Value, String> {
        self.post("/api/v1/providers/local/probe", json!({})).await
    }

    /// Two-step connect using the shared daemon API.
    pub async fn connect_provider(&self, body: Value) -> Result<Value, String> {
        self.post("/api/v1/providers/connect", body).await
    }

    /// Start provider sign-in flow (api_key/device_code/browser).
    pub async fn connect_start(&self, body: Value) -> Result<Value, String> {
        self.post("/api/v1/providers/connect/start", body).await
    }

    /// Poll a pending device-code sign-in flow.
    pub async fn connect_poll(&self, body: Value) -> Result<Value, String> {
        self.post("/api/v1/providers/connect/poll", body).await
    }

    /// Complete a browser/code-paste sign-in flow.
    pub async fn connect_complete(&self, body: Value) -> Result<Value, String> {
        self.post("/api/v1/providers/connect/complete", body).await
    }

    /// Verify a stored provider connection with one test call.
    pub async fn connect_verify(&self, body: Value) -> Result<Value, String> {
        self.post("/api/v1/providers/connect/verify", body).await
    }

    /// Discover active vertical workbench packs, modes, and panels.
    pub async fn verticals(&self) -> Result<Value, String> {
        self.get("/api/v1/verticals").await
    }

    /// Read one session's active vertical state.
    pub async fn session_vertical(&self, session: &str) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/sessions/{}/vertical",
            path_segment(session)?
        ))
        .await
    }

    /// Activate, switch, or clear a vertical/mode for one session.
    pub async fn set_session_vertical(&self, session: &str, body: Value) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/vertical", path_segment(session)?),
            body,
        )
        .await
    }

    /// Fetch one declarative panel payload.
    pub async fn panel_data(
        &self,
        vertical_id: &str,
        panel_id: &str,
        session: Option<&str>,
        cwd: &str,
    ) -> Result<Value, String> {
        let mut path = format!(
            "/api/v1/verticals/{}/panels/{}?cwd={}",
            path_segment(vertical_id)?,
            path_segment(panel_id)?,
            urlencode(cwd)
        );
        if let Some(session) = session {
            path.push_str(&format!("&session_id={}", urlencode(session)));
        }
        self.get(&path).await
    }

    /// Fetch evaluated status pills for one vertical pack.
    pub async fn pack_status_pills(&self, vertical_id: &str, cwd: &str) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/verticals/{}/status-pills?cwd={}",
            path_segment(vertical_id)?,
            urlencode(cwd)
        ))
        .await
    }

    /// Fetch typed settings for one vertical pack.
    pub async fn pack_settings(&self, vertical_id: &str) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/verticals/{}/settings",
            path_segment(vertical_id)?
        ))
        .await
    }

    /// Save pack-scoped settings for one vertical pack.
    pub async fn patch_pack_settings(
        &self,
        vertical_id: &str,
        values: Value,
    ) -> Result<Value, String> {
        self.patch(
            &format!("/api/v1/verticals/{}/settings", path_segment(vertical_id)?),
            json!({ "values": values }),
        )
        .await
    }

    /// Execute one guided action through its owning plugin.
    pub async fn execute_guided_action(&self, plugin: &str, body: Value) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/plugins/{}/execute", path_segment(plugin)?),
            body,
        )
        .await
    }

    /// List notes for one session.
    pub async fn session_notes(&self, session: &str) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/sessions/{}/notes",
            path_segment(session)?
        ))
        .await
    }

    /// Add a note to one session.
    pub async fn add_session_note(
        &self,
        session: &str,
        title: &str,
        body: &str,
    ) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/notes", path_segment(session)?),
            json!({"title": title, "body": body}),
        )
        .await
    }

    /// Delete one note from a session.
    pub async fn delete_session_note(&self, session: &str, note_id: &str) -> Result<Value, String> {
        self.delete(&format!(
            "/api/v1/sessions/{}/notes/{}",
            path_segment(session)?,
            path_segment(note_id)?
        ))
        .await
    }

    /// Run a registered plugin slash command through the daemon.
    pub async fn run_plugin_command(
        &self,
        command: &str,
        args: &[String],
        cwd: &str,
    ) -> Result<Value, String> {
        self.post(
            "/api/v1/commands/run",
            json!({"command": command, "args": args, "cwd": cwd}),
        )
        .await
    }

    /// List registered plugin slash commands.
    pub async fn plugin_commands(&self) -> Result<Value, String> {
        self.get("/api/v1/commands").await
    }

    /// Live test a configured provider.
    pub async fn test_provider(&self, provider: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/providers/{}/test", path_segment(provider)?),
            json!({}),
        )
        .await
    }

    /// Delete/disconnect a stored provider.
    pub async fn delete_provider(&self, provider: &str) -> Result<Value, String> {
        self.delete(&format!("/api/v1/providers/{}", path_segment(provider)?))
            .await
    }

    /// Model catalog.
    pub async fn models(&self) -> Result<Value, String> {
        self.get("/api/v1/models").await
    }

    /// Session list.
    pub async fn sessions(&self) -> Result<Value, String> {
        self.get("/api/v1/sessions").await
    }

    /// Session snapshot.
    pub async fn snapshot(&self, session: &str) -> Result<Value, String> {
        self.get(&format!("/api/v1/sessions/{}", path_segment(session)?))
            .await
    }

    /// Live connected MCP servers and tools for a session.
    pub async fn session_mcp(&self, session: &str) -> Result<Value, String> {
        self.get(&format!("/api/v1/sessions/{}/mcp", path_segment(session)?))
            .await
    }

    /// Events after a sequence.
    pub async fn events(&self, session: &str, after: u64, limit: u32) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/sessions/{}/events?after_seq={after}&limit={limit}",
            path_segment(session)?
        ))
        .await
    }

    /// Open the live session SSE stream starting after `after_seq`.
    pub async fn open_session_stream(
        &self,
        session: &str,
        after_seq: u64,
    ) -> Result<reqwest::Response, String> {
        let response = self
            .http
            .get(format!(
                "{}/api/v1/sessions/{}/stream?after_seq={after_seq}",
                self.base,
                path_segment(session)?
            ))
            .header("accept", "text/event-stream")
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(decode_error_message(status.as_u16(), &body));
        }
        Ok(response)
    }

    /// Create a session.
    pub async fn create_session(
        &self,
        cwd: &str,
        model: &str,
        title: &str,
        permission: &str,
    ) -> Result<Value, String> {
        self.create_session_with_environment(cwd, model, title, permission, None)
            .await
    }

    /// Create a session bound to an execution environment id (`local`,
    /// `wsl:<distro>`, or `ssh:<alias>`).
    pub async fn create_session_with_environment(
        &self,
        cwd: &str,
        model: &str,
        title: &str,
        permission: &str,
        environment: Option<&str>,
    ) -> Result<Value, String> {
        let mut body = json!({
            "cwd": cwd,
            "model": model,
            "title": title,
            "prompt": null,
            "permission": permission,
            "surface": "tui",
        });
        if let Some(environment) = environment.map(str::trim).filter(|id| !id.is_empty())
            && let Some(map) = body.as_object_mut()
        {
            map.insert("environment_id".to_string(), json!(environment));
        }
        self.post("/api/v1/sessions", body).await
    }

    /// Resolve a live session lazily.
    ///
    /// A draft workspace passes `current = None`; only then is a session POSTed
    /// to the daemon. Resuming an explicit session never writes an empty one.
    pub async fn ensure_session(
        &self,
        cwd: &str,
        model: &str,
        title: &str,
        permission: &str,
        current: Option<&str>,
    ) -> Result<Option<String>, String> {
        let (session, _notices) = self
            .ensure_session_with_environment(cwd, model, title, permission, current, None)
            .await?;
        Ok(session)
    }

    /// Resolve a live session lazily and bind a new session to `environment`.
    ///
    /// Returns the session ID and any visible `session_start` hook notices.
    pub async fn ensure_session_with_environment(
        &self,
        cwd: &str,
        model: &str,
        title: &str,
        permission: &str,
        current: Option<&str>,
        environment: Option<&str>,
    ) -> Result<(Option<String>, Vec<String>), String> {
        if let Some(session) = current {
            return Ok((Some(session.to_string()), Vec::new()));
        }
        let created = self
            .create_session_with_environment(cwd, model, title, permission, environment)
            .await?;
        let session = created["session"]["id"]
            .as_str()
            .ok_or("daemon did not return a session id")?
            .to_string();
        let notices = hook_notices(
            created
                .get("hooks")
                .and_then(|hooks| hooks.get("session_start")),
        );
        Ok((Some(session), notices))
    }

    /// Dispatch compaction lifecycle hooks for a session.
    pub async fn compact_session(&self, session: &str, body: Value) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/compact", path_segment(session)?),
            body,
        )
        .await
    }

    /// Submit a prompt and wait for the turn outcome.
    pub async fn prompt(&self, session: &str, text: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/prompt", path_segment(session)?),
            json!({"text": text}),
        )
        .await
    }

    /// Switch model without losing context.
    pub async fn set_model(&self, session: &str, model: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/model", path_segment(session)?),
            json!({"model": model}),
        )
        .await
    }

    /// Rename a session.
    pub async fn rename_session(&self, session: &str, title: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/rename", path_segment(session)?),
            json!({"title": title}),
        )
        .await
    }

    /// Branch a session.
    pub async fn branch(&self, session: &str, title: Option<&str>) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/branch", path_segment(session)?),
            json!({"title": title}),
        )
        .await
    }

    /// Continue a session in a new child session; the parent journal is kept.
    pub async fn handoff_session(
        &self,
        session: &str,
        title: Option<&str>,
    ) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/handoff", path_segment(session)?),
            json!({"title": title}),
        )
        .await
    }

    /// Delete a session journal.
    pub async fn delete_session(&self, session: &str) -> Result<Value, String> {
        self.delete(&format!("/api/v1/sessions/{}", path_segment(session)?))
            .await
    }

    /// List git-tracked workspace files for `@` mentions.
    /// Authorize one workspace before listing/reading mention files.
    pub async fn authorize_workspace(
        &self,
        cwd: &str,
        environment_id: &str,
    ) -> Result<Value, String> {
        self.post(
            "/api/v1/workspaces/authorize",
            json!({"cwd": cwd, "environment_id": environment_id}),
        )
        .await
    }

    pub async fn files(&self, cwd: &str, environment_id: &str) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/files?cwd={}&environment_id={}&limit=5000",
            urlencode(cwd),
            urlencode(environment_id)
        ))
        .await
    }

    /// Read one workspace file for a referenced `@path` mention.
    pub async fn file_content(
        &self,
        cwd: &str,
        environment_id: &str,
        path: &str,
    ) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/files/content?cwd={}&environment_id={}&path={}",
            urlencode(cwd),
            urlencode(environment_id),
            urlencode(path)
        ))
        .await
    }

    /// Read the session permission mode.
    pub async fn permission(&self, session: &str) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/sessions/{}/permission",
            path_segment(session)?
        ))
        .await
    }

    /// Set the session permission mode.
    pub async fn set_permission(&self, session: &str, mode: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/permission", path_segment(session)?),
            json!({"mode": mode}),
        )
        .await
    }

    /// Cancel the active turn.
    pub async fn cancel_turn(&self, session: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/cancel", path_segment(session)?),
            json!({}),
        )
        .await
    }

    /// Resolve a pending engine approval request.
    pub async fn resolve_approval(
        &self,
        session: &str,
        approval_id: &str,
        decision: &str,
    ) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/approvals", path_segment(session)?),
            json!({"approval_id": approval_id, "decision": decision}),
        )
        .await
    }

    /// Revert the newest checkpointed turn.
    pub async fn undo(&self, session: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/undo", path_segment(session)?),
            json!({}),
        )
        .await
    }

    /// Start a swarm.
    pub async fn start_swarm(&self, goal: &str, cwd: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/swarms",
            json!({"goal": goal, "cwd": cwd, "max_parallel": 2}),
        )
        .await
    }

    /// Swarm list.
    pub async fn swarms(&self) -> Result<Value, String> {
        self.get("/api/v1/swarms").await
    }

    /// Discovered skills for a workspace.
    pub async fn skills(&self, cwd: &str) -> Result<Value, String> {
        self.get(&format!("/api/v1/skills?cwd={}", urlencode(cwd)))
            .await
    }

    /// Swarm view.
    pub async fn swarm(&self, id: &str) -> Result<Value, String> {
        self.get(&format!("/api/v1/swarms/{}", path_segment(id)?))
            .await
    }

    /// Remember a CoALA item.
    pub async fn remember(&self, layer: &str, content: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/memory",
            json!({"layer": layer, "content": content}),
        )
        .await
    }

    /// List memory.
    pub async fn memories(&self, layer: &str, limit: u32) -> Result<Value, String> {
        self.get(&format!("/api/v1/memory?layer={layer}&limit={limit}"))
            .await
    }

    /// Search the journal.
    pub async fn search(&self, query: &str) -> Result<Value, String> {
        self.get(&format!("/api/v1/memory/search?q={}", urlencode(query)))
            .await
    }

    /// List automations and starter suggestions.
    pub async fn automations(&self) -> Result<Value, String> {
        self.get("/api/v1/automations").await
    }

    /// Synthesize a natural-language automation draft.
    pub async fn plan_automation(
        &self,
        description: &str,
        cwd: &str,
        model: &str,
    ) -> Result<Value, String> {
        self.post(
            "/api/v1/automations/plan",
            json!({ "description": description, "cwd": cwd, "model": model }),
        )
        .await
    }

    /// Fetch multi-key provider health overview.
    pub async fn providers_manage(&self) -> Result<Value, String> {
        self.get("/api/v1/providers/manage").await
    }

    /// Fetch Cordis plugin runtime overview.
    pub async fn plugins_overview(&self) -> Result<Value, String> {
        self.get("/api/v1/plugins").await
    }

    /// Fetch local telemetry summary.
    pub async fn telemetry_summary(&self) -> Result<Value, String> {
        self.get("/api/v1/telemetry/summary").await
    }

    /// Fetch the cumulative token usage and estimated spend of a session.
    pub async fn session_spend(&self, session_id: &str) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/sessions/{}/spend",
            path_segment(session_id)?
        ))
        .await
    }

    /// Persist active locale (`"en"` or `"tr"`).
    pub async fn patch_locale(&self, locale: &str) -> Result<Value, String> {
        self.patch_settings(json!({ "locale": locale })).await
    }

    /// Get settings.
    pub async fn settings(&self) -> Result<Value, String> {
        self.get("/api/v1/settings").await
    }

    /// List git repos discovered under cwd (or server default).
    pub async fn git_repos(&self, cwd: &str) -> Result<Value, String> {
        let q = urlencode(cwd);
        self.get(&format!("/api/v1/git/repos?cwd={q}")).await
    }

    /// List environments.
    pub async fn environments(&self) -> Result<Value, String> {
        self.get("/api/v1/environments").await
    }

    /// Read the daemon-wide active environment.
    pub async fn active_environment(&self) -> Result<Value, String> {
        self.get("/api/v1/environments/active").await
    }

    /// Persist the daemon-wide active environment.
    ///
    /// Older daemons do not expose this route; callers treat a `404` as a
    /// graceful no-op so environment selection keeps working offline.
    pub async fn set_active_environment(&self, id: &str) -> Result<Value, String> {
        self.post("/api/v1/environments/active", json!({ "id": id }))
            .await
    }

    /// Bind an environment to a session.
    pub async fn set_session_environment(&self, session: &str, id: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{}/environment", path_segment(session)?),
            json!({ "environment_id": id }),
        )
        .await
    }

    /// Browse a directory inside a WSL/SSH environment.
    pub async fn browse_environment(&self, env_id: &str, path: &str) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/environments/browse?env={}&path={}",
            urlencode(env_id),
            urlencode(path)
        ))
        .await
    }

    /// Update status (optionally refresh).
    pub async fn update_status(&self, refresh: bool) -> Result<Value, String> {
        if refresh {
            self.get("/api/v1/update/status?refresh=true").await
        } else {
            self.get("/api/v1/update/status").await
        }
    }

    /// Apply update.
    pub async fn update_apply(&self) -> Result<Value, String> {
        self.post("/api/v1/update/apply", json!({})).await
    }

    /// Diagnostics status.
    pub async fn diagnostics_status(&self) -> Result<Value, String> {
        self.get("/api/v1/telemetry/diagnostics").await
    }

    /// Set diagnostics enabled/disabled.
    pub async fn diagnostics_set(&self, enabled: bool) -> Result<Value, String> {
        self.post(
            "/api/v1/telemetry/diagnostics",
            json!({ "enabled": enabled }),
        )
        .await
    }

    /// Send bug report.
    pub async fn bug_report(&self, title: &str, notes: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/telemetry/bug-report",
            json!({ "title": title, "notes": notes }),
        )
        .await
    }

    /// Scan import sources.
    pub async fn import_scan(&self) -> Result<Value, String> {
        self.get("/api/v1/import/scan").await
    }

    /// Preview import sources.
    pub async fn import_preview(&self, sources: Value) -> Result<Value, String> {
        self.post("/api/v1/import/preview", json!({ "sources": sources }))
            .await
    }

    /// Apply import sources.
    pub async fn import_apply(&self, sources: Value) -> Result<Value, String> {
        self.post("/api/v1/import/apply", json!({ "sources": sources }))
            .await
    }

    /// Patch settings.
    pub async fn patch_settings(&self, patch: Value) -> Result<Value, String> {
        self.patch("/api/v1/settings", patch).await
    }
}

/// One poll snapshot.
#[derive(Debug, Clone, Default)]
pub struct PollSnapshot {
    /// Session this snapshot belongs to.
    pub session_id: Option<String>,
    /// Selection generation this snapshot belongs to.
    pub generation: u64,
    /// Providers.
    pub providers: Value,
    /// Models.
    pub models: Value,
    /// Sessions.
    pub sessions: Value,
    /// Session snapshot.
    pub session: Option<Value>,
    /// New durable events.
    pub events: Vec<Value>,
    /// Swarm view.
    pub swarm: Option<Value>,
    /// Session permission mode.
    pub permission: Option<String>,
    /// Live connected MCP servers and tools for the selected session.
    pub session_mcp: Option<Value>,
    /// Active vertical ownership and mode for the selected session.
    pub session_vertical: Option<Value>,
}

/// Selection context captured when an async vertical request starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionScope {
    /// Session id selected when the request started.
    pub session: Option<String>,
    /// Selection generation when the request started.
    pub generation: u64,
}

impl SelectionScope {
    /// Build a scope for the selected session and generation.
    #[must_use]
    pub fn new(session: Option<String>, generation: u64) -> Self {
        Self {
            session,
            generation,
        }
    }

    /// Whether the current selection still matches this scope.
    #[must_use]
    pub fn matches(&self, session: Option<&str>, generation: u64) -> bool {
        self.generation == generation && self.session.as_deref() == session
    }
}

/// Messages from background tasks to the UI.
#[derive(Debug)]
pub enum UiEvent {
    /// Poller snapshot.
    Snapshot(Box<PollSnapshot>),
    /// Live incremental assistant text from the session SSE stream.
    AssistantDelta {
        /// Session the delta belongs to.
        session: String,
        /// Selection generation that opened the stream.
        generation: u64,
        /// Turn the delta belongs to, when the daemon reported one.
        turn_id: Option<String>,
        /// Incremental assistant text.
        text: String,
        /// Incremental reasoning text, when present.
        reasoning: Option<String>,
    },
    /// A prompt finished.
    PromptDone {
        /// Whether it completed.
        ok: bool,
        /// Whether the turn paused cleanly at the step budget.
        paused: bool,
        /// Whether the user cancelled the turn. A cancellation is an expected
        /// outcome, not a failure: only the durable turn_cancelled event
        /// renders its note.
        cancelled: bool,
        /// Whether the verification checks were still failing when the retry
        /// budget ran out. The answer is already journaled as an assistant
        /// message and the durable verification_completed event renders the
        /// failing checks, so this is an outcome, not a turn error.
        verification_failed: bool,
        /// Session id.
        session: String,
        /// Assistant text or error.
        message: String,
    },
    /// A command finished.
    ActionDone {
        /// Status message.
        message: String,
        /// New active session, when switched.
        session: Option<String>,
    },
    /// Memory rows.
    Memory(Vec<String>),
    /// Automations overlay rows.
    Automations(Vec<String>),
    /// Multi-key providers overlay rows.
    ProvidersManage(Vec<String>),
    /// Cordis plugins overlay rows.
    Plugins(Vec<String>),
    /// Declarative vertical panel rows bound to their originating selection.
    Panels {
        /// Rows to display.
        rows: Vec<String>,
        /// Selection that requested this display.
        scope: SelectionScope,
        /// Active vertical id captured when the display was requested.
        vertical: Option<String>,
    },
    /// Per-session notes object.
    Notes(Value),
    /// Session vertical activation object bound to its originating selection.
    SessionVertical {
        /// Selection that requested this response.
        scope: SelectionScope,
        /// Session vertical payload.
        value: Value,
    },
    /// Discovered vertical packs object.
    Verticals(Value),
    /// Evaluated status pills payload bound to its originating vertical.
    StatusPills {
        /// Selection that requested this response.
        scope: SelectionScope,
        /// Vertical id whose pills were evaluated.
        vertical: String,
        /// Monotonic refresh sequence captured before the request started.
        status_pills_seq: u64,
        /// Status pill payload.
        value: Value,
    },
    /// Pack-scoped settings payload bound to its originating vertical.
    PackSettings {
        /// Selection that requested this response.
        scope: SelectionScope,
        /// Vertical id whose settings were loaded.
        vertical: String,
        /// Pack settings payload.
        value: Value,
    },
    /// Skills overlay rows.
    Skills(Vec<String>),
    /// Telemetry usage overlay rows.
    Usage(Vec<String>),
    /// Active session title changed.
    Renamed {
        /// Final stored title.
        title: String,
    },
    /// Workspace file index for `@` mentions.
    Files(Vec<String>),
    /// An enriched prompt is ready to submit or queue after async mention loads.
    PromptReady {
        /// Final prompt text including attached file context.
        text: String,
    },
    /// Manual compaction hook request finished.
    CompactDone {
        /// Session the request belonged to.
        session: String,
        /// Selection generation when the request started.
        generation: u64,
        /// Local messages dropped on success.
        dropped: usize,
        /// Local messages retained on success.
        retained: usize,
        /// Visible hook notices on success, or the daemon error.
        result: Result<Vec<String>, String>,
    },
    /// Visible lifecycle hook notices for the active session.
    HookNotices {
        /// Session the notices belong to.
        session: String,
        /// Visible hook messages.
        notices: Vec<String>,
    },
    /// Fatal poller error.
    Error(String),
}

/// Visible hook messages extracted from a hook report JSON object.
///
/// Supports both the compact response shape (`visible_messages: [...]`) and the
/// real `HookDispatchReport` wire shape (`results[].{plugin,hook,message}`).
#[must_use]
pub fn hook_notices(report: Option<&Value>) -> Vec<String> {
    let Some(report) = report else {
        return Vec::new();
    };
    if let Some(messages) = report.get("visible_messages").and_then(Value::as_array) {
        return messages
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    }
    report
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|result| {
            let message = result.get("message")?.as_str()?;
            let plugin = result
                .get("plugin")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let hook = result
                .get("hook")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            Some(format!("[hook:{plugin}/{hook}] {message}"))
        })
        .collect()
}

/// Outcome of delivering one UI event.
///
/// Saturation and disconnection must stay distinguishable: a temporarily full
/// channel is backpressure the producer can absorb, while a disconnected
/// channel means no later event can ever be delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    /// The event reached the channel.
    Sent,
    /// The channel stayed full through every retry; the event was not delivered.
    Saturated,
    /// The render loop is gone; no later event can be delivered either.
    Disconnected,
}

/// Deliver one UI event without ever blocking the render loop.
///
/// The channel is bounded: snapshots are coalesced and, under extreme
/// backpressure, a non-critical event is dropped rather than growing memory
/// without bound. Terminal prompt results retry a few frames first.
pub async fn push_event(tx: &std::sync::mpsc::SyncSender<UiEvent>, event: UiEvent) -> PushOutcome {
    use std::sync::mpsc::TrySendError;
    match tx.try_send(event) {
        Ok(()) => PushOutcome::Sent,
        Err(TrySendError::Full(mut event)) => {
            for _ in 0..4 {
                tokio::time::sleep(Duration::from_millis(5)).await;
                match tx.try_send(event) {
                    Ok(()) => return PushOutcome::Sent,
                    Err(TrySendError::Full(returned)) => event = returned,
                    Err(TrySendError::Disconnected(_)) => return PushOutcome::Disconnected,
                }
            }
            PushOutcome::Saturated
        }
        Err(TrySendError::Disconnected(_)) => PushOutcome::Disconnected,
    }
}

/// Poll the daemon until the channel closes.
pub async fn poll_loop(
    client: DaemonClient,
    active_session: Arc<Mutex<Option<String>>>,
    generation: Arc<std::sync::atomic::AtomicU64>,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let mut last_session: Option<String> = None;
    let mut last_generation = 0u64;
    let mut last_seq = 0u64;
    let mut stream_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut stream_pending = false;
    loop {
        // Capture the selection once. Every cursor reset, event request, and
        // snapshot tag in this iteration belongs to this same session.
        let selected = active_session
            .lock()
            .ok()
            .and_then(|session| session.clone());
        let selected_generation = generation.load(std::sync::atomic::Ordering::SeqCst);
        if selected != last_session || selected_generation != last_generation {
            if let Some(task) = stream_task.take() {
                task.abort();
            }
            last_session = selected.clone();
            last_generation = selected_generation;
            last_seq = 0;
            // Open the stream only after this iteration has read the journal
            // tail, so the stream starts from a real cursor. A sentinel beyond
            // the tail would be rejected or normalised by the daemon.
            stream_pending = selected.is_some();
        }
        let mut snapshot = PollSnapshot {
            generation: selected_generation,
            ..PollSnapshot::default()
        };
        if let Ok(providers) = client.providers().await {
            snapshot.providers = providers;
        }
        if let Ok(models) = client.models().await {
            snapshot.models = models;
        }
        if let Ok(sessions) = client.sessions().await {
            snapshot.sessions = sessions;
        }
        if let Some(session) = selected {
            snapshot.session_id = Some(session.clone());
            if let Ok(permission) = client.permission(&session).await
                && let Some(mode) = permission["mode"].as_str()
            {
                snapshot.permission = Some(mode.to_string());
            }
            if let Ok(view) = client.snapshot(&session).await {
                snapshot.session = Some(view);
            }
            if let Ok(view) = client.session_mcp(&session).await {
                snapshot.session_mcp = Some(view);
            }
            if let Ok(view) = client.session_vertical(&session).await {
                snapshot.session_vertical = Some(view);
            }
            while let Ok(page) = client.events(&session, last_seq, 200).await {
                let events = page["events"].as_array().cloned().unwrap_or_default();
                if events.is_empty() {
                    break;
                }
                last_seq = events
                    .last()
                    .and_then(|event| event["seq"].as_u64())
                    .unwrap_or(last_seq);
                let count = events.len();
                snapshot.events.extend(events);
                if count < 200 {
                    break;
                }
            }
        }
        if let Ok(list) = client.swarms().await
            && let Some(id) = list["runs"]
                .as_array()
                .and_then(|runs| runs.first())
                .and_then(|run| run["id"].as_str())
            && let Ok(view) = client.swarm(id).await
        {
            snapshot.swarm = Some(view);
        }
        if stream_pending && let Some(session) = snapshot.session_id.clone() {
            // `last_seq` is the durable tail this iteration just read: a cursor
            // the daemon can use for both live events and lag recovery.
            stream_task = Some(tokio::spawn(stream_session_deltas(
                client.clone(),
                session,
                selected_generation,
                last_seq,
                tx.clone(),
            )));
            stream_pending = false;
        }
        if tx.send(UiEvent::Snapshot(Box::new(snapshot))).is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(650)).await;
    }
}

/// Merge a reasoning run with a newer fragment, keeping the order.
fn merge_reasoning(prefix: Option<String>, next: Option<String>) -> Option<String> {
    match (prefix, next) {
        (Some(mut head), Some(tail)) => {
            head.push_str(&tail);
            Some(head)
        }
        (head @ Some(_), None) => head,
        (None, tail) => tail,
    }
}

/// Longest run of unsent delta text a stream keeps for one turn.
const MAX_BUFFERED_DELTA_BYTES: usize = 256 * 1024;

/// Follow live session SSE deltas and forward incremental assistant text.
///
/// Reconnects with a short backoff while the session stays selected. Durable
/// events remain owned by the poller; this task only forwards ephemeral deltas.
/// A full UI channel is temporary backpressure, not a lost render loop: unsent
/// text stays buffered in order and merges into the next delta, so a stalled
/// frame cannot disable live deltas for the rest of the selection. Only a
/// disconnected channel ends the task.
pub async fn stream_session_deltas(
    client: DaemonClient,
    session: String,
    generation: u64,
    mut after_seq: u64,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let mut buffered: Option<(Option<String>, String, Option<String>)> = None;
    loop {
        if let Ok(mut response) = client.open_session_stream(&session, after_seq).await {
            let mut decoder = fcode_provider::SseStreamDecoder::new();
            while let Ok(Some(chunk)) = response.chunk().await {
                let Ok(events) = decoder.feed(&chunk) else {
                    break;
                };
                for event in events {
                    let Ok(payload) = serde_json::from_str::<Value>(&event.data) else {
                        continue;
                    };
                    match event.event.as_deref() {
                        Some("delta") => {
                            if payload["session_id"].as_str() != Some(session.as_str()) {
                                continue;
                            }
                            let turn_id = payload["turn_id"].as_str().map(str::to_string);
                            let text = payload["text"].as_str().unwrap_or("").to_string();
                            let reasoning = payload["reasoning"]
                                .as_str()
                                .filter(|value| !value.is_empty())
                                .map(str::to_string);
                            if text.is_empty() && reasoning.is_none() {
                                continue;
                            }
                            // Continue the run the render loop could not accept
                            // yet. A run of another turn is never mixed in; its
                            // text arrives durably instead.
                            let (turn_id, text, reasoning) = match buffered.take() {
                                Some((buffer_turn, mut buffer_text, buffer_reasoning))
                                    if buffer_turn == turn_id =>
                                {
                                    buffer_text.push_str(&text);
                                    (
                                        buffer_turn,
                                        buffer_text,
                                        merge_reasoning(buffer_reasoning, reasoning),
                                    )
                                }
                                _ => (turn_id, text, reasoning),
                            };
                            if text.len() > MAX_BUFFERED_DELTA_BYTES {
                                // Unbounded growth is worse than a provisional
                                // bubble the durable message will replace.
                                continue;
                            }
                            let parts = (turn_id, text, reasoning);
                            match push_event(
                                &tx,
                                UiEvent::AssistantDelta {
                                    session: session.clone(),
                                    generation,
                                    turn_id: parts.0.clone(),
                                    text: parts.1.clone(),
                                    reasoning: parts.2.clone(),
                                },
                            )
                            .await
                            {
                                PushOutcome::Sent => {}
                                PushOutcome::Saturated => buffered = Some(parts),
                                PushOutcome::Disconnected => return,
                            }
                        }
                        Some("session") => {
                            if let Some(seq) = payload["seq"].as_u64() {
                                after_seq = after_seq.max(seq);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        // Give a recovered render loop the buffered run before reconnecting.
        if let Some(parts) = buffered.take() {
            match push_event(
                &tx,
                UiEvent::AssistantDelta {
                    session: session.clone(),
                    generation,
                    turn_id: parts.0.clone(),
                    text: parts.1.clone(),
                    reasoning: parts.2.clone(),
                },
            )
            .await
            {
                PushOutcome::Sent => {}
                PushOutcome::Saturated => {
                    // Still unwritable: keep the run for the next connection
                    // instead of losing it while the stream reconnects.
                    buffered = Some(parts);
                }
                PushOutcome::Disconnected => return,
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Submit a prompt in the background.
pub async fn submit_prompt(
    client: DaemonClient,
    session: String,
    text: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    match client.prompt(&session, &text).await {
        Ok(outcome) => {
            let stop = outcome["stop"].as_str().unwrap_or("completed");
            let ok = stop == "completed";
            let paused = stop == "paused";
            let cancelled = stop == "cancelled";
            // `failed` is the verification stop: the engine journaled the
            // final answer and a verification_completed event, so the runner
            // must report the outcome instead of repeating the answer as an
            // error bubble.
            let verification_failed = stop == "failed";
            let message = outcome["assistantText"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| stop.to_string());
            let notices = hook_notices(
                outcome
                    .get("hooks")
                    .and_then(|hooks| hooks.get("prompt_sent")),
            );
            if !notices.is_empty() {
                let _ = push_event(
                    &tx,
                    UiEvent::HookNotices {
                        session: session.clone(),
                        notices,
                    },
                )
                .await;
            }
            push_event(
                &tx,
                UiEvent::PromptDone {
                    ok,
                    paused,
                    cancelled,
                    verification_failed,
                    session,
                    message,
                },
            )
            .await;
        }
        Err(error) => {
            push_event(
                &tx,
                UiEvent::PromptDone {
                    ok: false,
                    paused: false,
                    cancelled: false,
                    verification_failed: false,
                    session,
                    message: error,
                },
            )
            .await;
        }
    }
}

/// Switch model in the background.
pub async fn switch_model(
    client: DaemonClient,
    session: String,
    model: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let message = match client.set_model(&session, &model).await {
        Ok(_) => format!("model switched to {model}"),
        Err(error) => format!("model switch failed: {error}"),
    };
    push_event(
        &tx,
        UiEvent::ActionDone {
            message,
            session: None,
        },
    )
    .await;
}

/// Rename a session in the background.
pub async fn rename_session(
    client: DaemonClient,
    session: String,
    title: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    match client.rename_session(&session, &title).await {
        Ok(value) => {
            let final_title = value["session"]["title"]
                .as_str()
                .unwrap_or(title.as_str())
                .to_string();
            push_event(&tx, UiEvent::Renamed { title: final_title }).await;
        }
        Err(error) => {
            push_event(
                &tx,
                UiEvent::ActionDone {
                    message: format!("rename failed: {error}"),
                    session: None,
                },
            )
            .await;
        }
    }
}

/// Branch a session in the background.
pub async fn branch_session(
    client: DaemonClient,
    session: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    match client.branch(&session, None).await {
        Ok(value) => {
            let new_session = value["session"]["id"].as_str().map(str::to_string);
            let message = new_session
                .as_ref()
                .map(|id| format!("branched · {id}"))
                .unwrap_or_else(|| "branch created".to_string());
            push_event(
                &tx,
                UiEvent::ActionDone {
                    message,
                    session: new_session,
                },
            )
            .await;
        }
        Err(error) => {
            push_event(
                &tx,
                UiEvent::ActionDone {
                    message: format!("branch failed: {error}"),
                    session: None,
                },
            )
            .await;
        }
    }
}

/// Revert the newest checkpointed turn in the background.
pub async fn undo_session(
    client: DaemonClient,
    session: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let message = match client.undo(&session).await {
        Ok(value) => {
            let files = value["reverted"]
                .as_array()
                .map(|items| items.len())
                .unwrap_or(0);
            format!("undo restored {files} file(s); diff cleared")
        }
        Err(error) => format!("undo failed: {error}"),
    };
    push_event(
        &tx,
        UiEvent::ActionDone {
            message,
            session: None,
        },
    )
    .await;
}

/// Start a swarm in the background.
pub async fn start_swarm(
    client: DaemonClient,
    goal: String,
    cwd: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let message = match client.start_swarm(&goal, &cwd).await {
        Ok(value) => format!(
            "swarm started · {}",
            value["swarmId"].as_str().unwrap_or("?")
        ),
        Err(error) => format!("swarm failed to start: {error}"),
    };
    push_event(
        &tx,
        UiEvent::ActionDone {
            message,
            session: None,
        },
    )
    .await;
}

/// Remember a memory item in the background.
pub async fn remember(
    client: DaemonClient,
    layer: String,
    content: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let message = match client.remember(&layer, &content).await {
        Ok(_) => format!("remembered in {layer}"),
        Err(error) => format!("memory failed: {error}"),
    };
    push_event(
        &tx,
        UiEvent::ActionDone {
            message,
            session: None,
        },
    )
    .await;
}

/// Load memory rows for the explorer.
pub async fn load_memory(
    client: DaemonClient,
    layer: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let rows = match client.memories(&layer, 20).await {
        Ok(value) => value["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                format!(
                    "{}  {}",
                    item["layer"].as_str().unwrap_or(""),
                    item["content"].as_str().unwrap_or("")
                )
            })
            .collect(),
        Err(error) => vec![format!("memory error: {error}")],
    };
    push_event(&tx, UiEvent::Memory(rows)).await;
}

/// Resolve an engine approval in the background.
pub async fn submit_approval(
    client: DaemonClient,
    session: String,
    approval_id: String,
    decision: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let message = match client
        .resolve_approval(&session, &approval_id, &decision)
        .await
    {
        Ok(_) => format!("approval sent · {decision}"),
        Err(error) => format!("approval failed: {error}"),
    };
    push_event(
        &tx,
        UiEvent::ActionDone {
            message,
            session: None,
        },
    )
    .await;
}

/// Cancel the active turn in the background.
pub async fn cancel_turn(
    client: DaemonClient,
    session: String,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    let message = match client.cancel_turn(&session).await {
        Ok(_) => "cancel requested".to_string(),
        Err(error) => format!("cancel failed: {error}"),
    };
    push_event(
        &tx,
        UiEvent::ActionDone {
            message,
            session: None,
        },
    )
    .await;
}

fn collapse_backend_prefix(message: &str) -> String {
    const PREFIX: &str = "model backend failed: ";
    let mut text = message.trim();
    let had_prefix = text.starts_with(PREFIX);
    while let Some(rest) = text.strip_prefix(PREFIX) {
        text = rest.trim_start();
    }
    if had_prefix {
        format!("{PREFIX}{text}")
    } else {
        text.to_string()
    }
}

fn decode_error_message(status: u16, body: &str) -> String {
    let parsed = serde_json::from_str::<Value>(body).ok().and_then(|value| {
        value
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let message = parsed.unwrap_or_else(|| body.trim().chars().take(400).collect());
    format!(
        "daemon HTTP {status}: {}",
        collapse_backend_prefix(&message)
    )
}

async fn decode(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    let body = response.text().await.map_err(|error| error.to_string())?;
    if !status.is_success() {
        return Err(decode_error_message(status.as_u16(), &body));
    }
    if body.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&body).map_err(|error| error.to_string())
}

/// Encode an id as exactly one path segment.
///
/// Ids can be user input, and a raw `/`, `?`, or `#` would address a different
/// daemon route. Dot segments are refused instead: URL parsers resolve even
/// `%2E%2E` as `..`, so encoding cannot keep them in place.
fn path_segment(id: &str) -> Result<String, String> {
    if matches!(id, "." | "..") {
        return Err(format!("invalid id `{id}`"));
    }
    Ok(urlencode(id))
}

fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Append an OpenCode-style `#variant` reasoning suffix to a bare route.
#[must_use]
pub fn model_with_effort(model: &str, effort: &str) -> String {
    let base = model.split('#').next().unwrap_or(model).trim();
    let effort = effort.trim();
    if base.is_empty() || effort.is_empty() {
        model.to_string()
    } else {
        format!("{base}#{effort}")
    }
}

#[cfg(test)]
mod v105_tests {
    use super::*;

    #[test]
    fn model_with_effort_appends_variant_and_replaces_existing() {
        assert_eq!(
            model_with_effort("openai/gpt-5.5", "high"),
            "openai/gpt-5.5#high"
        );
        assert_eq!(
            model_with_effort("openai/gpt-5.5#low", "max"),
            "openai/gpt-5.5#max"
        );
        assert_eq!(model_with_effort("openai/gpt-5.5", ""), "openai/gpt-5.5");
    }

    #[test]
    fn daemon_error_body_is_parsed_and_single_wrapped() {
        let body = r#"{"code":"Backend","message":"model backend failed: model backend failed: provider returned HTTP 404"}"#;
        let message = decode_error_message(502, body);
        assert_eq!(
            message,
            "daemon HTTP 502: model backend failed: provider returned HTTP 404"
        );
        assert_eq!(message.matches("model backend failed:").count(), 1);
    }

    #[test]
    fn hook_notices_extract_visible_messages() {
        // Compact endpoint returns top-level visible_messages.
        let compact_report = json!({
            "visible_messages": [
                "[hook:demo/a] warning on prompt_sent: watch out",
                "[hook:demo/b] failed on prompt_sent (timed_out): boom"
            ]
        });
        assert_eq!(
            hook_notices(Some(&compact_report)),
            vec![
                "[hook:demo/a] warning on prompt_sent: watch out".to_string(),
                "[hook:demo/b] failed on prompt_sent (timed_out): boom".to_string(),
            ]
        );

        // Session/prompt hook responses embed the real HookDispatchReport shape.
        let real_report = fcode_plugin::HookDispatchReport {
            event: "prompt_sent".to_string(),
            blocked: false,
            results: vec![
                fcode_plugin::HookResult {
                    plugin: "demo".to_string(),
                    hook: "a".to_string(),
                    event: "prompt_sent".to_string(),
                    action: "warn".to_string(),
                    status: fcode_plugin::HookOutcomeKind::Failed,
                    ok: false,
                    blocked: false,
                    exit_code: Some(2),
                    message: Some("warning on prompt_sent: watch out".to_string()),
                    stdout: String::new(),
                    stderr: String::new(),
                    duration_ms: 1,
                },
                fcode_plugin::HookResult {
                    plugin: "demo".to_string(),
                    hook: "b".to_string(),
                    event: "prompt_sent".to_string(),
                    action: "observe".to_string(),
                    status: fcode_plugin::HookOutcomeKind::TimedOut,
                    ok: false,
                    blocked: false,
                    exit_code: None,
                    message: Some("failed on prompt_sent (timed_out): boom".to_string()),
                    stdout: String::new(),
                    stderr: String::new(),
                    duration_ms: 5,
                },
                fcode_plugin::HookResult {
                    plugin: "demo".to_string(),
                    hook: "silent".to_string(),
                    event: "prompt_sent".to_string(),
                    action: "observe".to_string(),
                    status: fcode_plugin::HookOutcomeKind::Ok,
                    ok: true,
                    blocked: false,
                    exit_code: Some(0),
                    message: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    duration_ms: 1,
                },
            ],
        };
        let serialized = serde_json::to_value(&real_report).expect("serialize hook report");
        assert!(serialized.get("visible_messages").is_none());
        assert_eq!(
            hook_notices(Some(&serialized)),
            vec![
                "[hook:demo/a] warning on prompt_sent: watch out".to_string(),
                "[hook:demo/b] failed on prompt_sent (timed_out): boom".to_string(),
            ]
        );
        assert!(hook_notices(None).is_empty());
    }

    #[test]
    fn policy_denied_error_body_is_not_wrapped_as_backend_failure() {
        let body = r#"{"code":"ToolPolicyDenied","message":"tool policy denied: command `python` is not on the shell allowlist; approve in ask mode or add FCODE_SHELL_ALLOWLIST"}"#;
        let message = decode_error_message(403, body);
        assert!(
            message.contains("daemon HTTP 403: tool policy denied:"),
            "{message}"
        );
        assert!(message.contains("python"), "{message}");
        assert!(!message.contains("model backend failed:"), "{message}");
    }

    #[tokio::test]
    async fn sse_delta_events_forward_to_ui_channel() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let body = concat!(
                    "event: delta\n",
                    "data: {\"session_id\":\"s1\",\"turn_id\":\"t1\",\"text\":\"Hel\",\"reasoning\":\"think \"}\n\n",
                    "event: delta\n",
                    "data: {\"session_id\":\"s1\",\"turn_id\":\"t1\",\"text\":\"lo\",\"reasoning\":null}\n\n"
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        let client = DaemonClient::new(format!("http://{addr}")).expect("client");
        let (tx, rx) = std::sync::mpsc::sync_channel::<UiEvent>(8);
        let task = tokio::spawn(stream_session_deltas(
            client,
            "s1".to_string(),
            7,
            u64::MAX,
            tx,
        ));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut deltas = Vec::new();
        while deltas.len() < 2 && tokio::time::Instant::now() < deadline {
            while let Ok(event) = rx.try_recv() {
                if let UiEvent::AssistantDelta {
                    session,
                    generation,
                    turn_id,
                    text,
                    reasoning,
                } = event
                {
                    assert_eq!(session, "s1");
                    assert_eq!(generation, 7);
                    assert_eq!(turn_id.as_deref(), Some("t1"));
                    deltas.push((text, reasoning));
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        task.abort();
        let _ = task.await;
        server.join().expect("server thread");
        assert_eq!(
            deltas,
            vec![
                ("Hel".to_string(), Some("think ".to_string())),
                ("lo".to_string(), None),
            ]
        );
    }

    #[tokio::test]
    async fn push_event_distinguishes_saturation_from_disconnection() {
        let event = |text: &str| UiEvent::AssistantDelta {
            session: "s1".to_string(),
            generation: 1,
            turn_id: Some("t1".to_string()),
            text: text.to_string(),
            reasoning: None,
        };
        // A full channel is backpressure the producer can survive...
        let (tx, _rx) = std::sync::mpsc::sync_channel::<UiEvent>(1);
        assert_eq!(push_event(&tx, event("a")).await, PushOutcome::Sent);
        assert_eq!(
            push_event(&tx, event("b")).await,
            PushOutcome::Saturated,
            "a full channel with a live receiver is saturation, not death"
        );
        // ...while a dropped receiver ends the producer for good.
        let (tx, rx) = std::sync::mpsc::sync_channel::<UiEvent>(1);
        drop(rx);
        assert_eq!(push_event(&tx, event("c")).await, PushOutcome::Disconnected);
    }

    #[tokio::test]
    async fn stream_task_survives_channel_saturation_without_losing_text() {
        // Connection 1 floods deltas while nobody reads the UI channel; the
        // task must buffer (not quit), reconnect, and still deliver every
        // character exactly once in order.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let _server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let mut connections = listener.incoming();
            if let Some(Ok(mut stream)) = connections.next() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let body = concat!(
                    "event: delta\n",
                    "data: {\"session_id\":\"s1\",\"turn_id\":\"t1\",\"text\":\"a\"}\n\n",
                    "event: delta\n",
                    "data: {\"session_id\":\"s1\",\"turn_id\":\"t1\",\"text\":\"b\"}\n\n",
                    "event: delta\n",
                    "data: {\"session_id\":\"s1\",\"turn_id\":\"t1\",\"text\":\"c\"}\n\n"
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
            // Later reconnects stay quiet but short, so each reconnect cycle
            // retries the buffered run until the test drains the channel.
            for mut stream in connections.take(8).flatten() {
                let mut sink = [0u8; 256];
                let _ = stream.read(&mut sink);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let client = DaemonClient::new(format!("http://{addr}")).expect("client");
        let (tx, rx) = std::sync::mpsc::sync_channel::<UiEvent>(1);
        let task = tokio::spawn(stream_session_deltas(client, "s1".to_string(), 3, 0, tx));
        // Let the burst hit the saturated channel before reading anything.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut text = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while text != "abc" && tokio::time::Instant::now() < deadline {
            if let Ok(event) = rx.try_recv() {
                if let UiEvent::AssistantDelta { text: chunk, .. } = event {
                    text.push_str(&chunk);
                }
            } else {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        task.abort();
        let _ = task.await;
        assert_eq!(
            text, "abc",
            "saturation may coalesce deltas but never drop, duplicate, or reorder them"
        );
        // The fake server parks on accept once the task is gone; joining it
        // would block forever, so it is left to exit with the test binary.
    }

    #[tokio::test]
    async fn poll_loop_opens_the_stream_at_the_durable_journal_tail() {
        // The stream cursor must be the real journal tail the poller just
        // read. A sentinel cursor would make the daemon clamp the subscription
        // to the end of the journal and lose the live durable events.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let stream_queries: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let queries = std::sync::Arc::clone(&stream_queries);
        let vertical_queries: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let vertical_requests = std::sync::Arc::clone(&vertical_queries);
        let _server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            for connection in listener.incoming().take(200) {
                let Ok(mut stream) = connection else { continue };
                let mut buffer = [0u8; 2048];
                let Ok(read) = stream.read(&mut buffer) else {
                    continue;
                };
                let first_line = String::from_utf8_lossy(&buffer[..read])
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string();
                let path = first_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_string();
                let body = if path.contains("/stream") {
                    queries
                        .lock()
                        .expect("queries")
                        .push(path.split('?').nth(1).unwrap_or("").to_string());
                    String::new()
                } else if path.contains("/events") {
                    if path.contains("after_seq=0&") || path.ends_with("after_seq=0") {
                        r#"{"events":[{"seq":1,"kind":{"type":"session_started","data":{}}},
                           {"seq":2,"kind":{"type":"user_message","data":{"turn_id":"t1","text":"hi"}}},
                           {"seq":3,"kind":{"type":"assistant_message","data":{"turn_id":"t1","text":"yo"}}}]}"#
                            .to_string()
                    } else {
                        r#"{"events":[]}"#.to_string()
                    }
                } else if path.ends_with("/vertical") {
                    vertical_requests
                        .lock()
                        .expect("vertical queries")
                        .push(path.clone());
                    r#"{"vertical":{"id":"pack-a","display_name":"Pack A"},"mode":null}"#
                        .to_string()
                } else {
                    "{}".to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        let client = DaemonClient::new(format!("http://{addr}")).expect("client");
        let active = Arc::new(Mutex::new(Some("s1".to_string())));
        let generation = Arc::new(std::sync::atomic::AtomicU64::new(1));
        let (tx, rx) = std::sync::mpsc::sync_channel::<UiEvent>(32);
        let task = tokio::spawn(poll_loop(client, active, generation, tx));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let opened = loop {
            let queries = stream_queries.lock().expect("queries").clone();
            if !queries.is_empty() {
                break queries;
            }
            while rx.try_recv().is_ok() {}
            if tokio::time::Instant::now() > deadline {
                panic!("poll_loop never opened the session stream");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        task.abort();
        let _ = task.await;
        for query in &opened {
            assert_eq!(
                query, "after_seq=3",
                "the stream must start at the durable journal tail, never a sentinel"
            );
        }
        let verticals = vertical_queries.lock().expect("vertical queries").clone();
        assert!(
            verticals
                .iter()
                .any(|path| path == "/api/v1/sessions/s1/vertical"),
            "the poller must load the selected session's vertical: {verticals:?}"
        );
    }

    #[tokio::test]
    async fn submit_prompt_maps_failed_stop_to_a_verification_outcome() {
        // The daemon reports `stop: "failed"` when the verification retry
        // budget ran out with checks still failing. The answer is already
        // journaled, so submit_prompt must flag the verification outcome
        // instead of leaving the runner to render the answer as an error.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let body = concat!(
                    r#"{"stop":"failed","assistantText":"final answer","#,
                    r#""verificationStatus":"failed"}"#
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        let client = DaemonClient::new(format!("http://{addr}")).expect("client");
        let (tx, rx) = std::sync::mpsc::sync_channel::<UiEvent>(4);
        submit_prompt(client, "s1".to_string(), "go".to_string(), tx).await;
        let event = rx.try_recv().expect("prompt done event");
        match event {
            UiEvent::PromptDone {
                ok,
                paused,
                cancelled,
                verification_failed,
                session,
                message,
            } => {
                assert!(!ok, "a verification failure is not a completed turn");
                assert!(!paused);
                assert!(!cancelled);
                assert!(
                    verification_failed,
                    "stop=failed must surface as the verification outcome"
                );
                assert_eq!(session, "s1");
                assert_eq!(message, "final answer");
            }
            other => panic!("unexpected event: {other:?}"),
        }
        server.join().expect("server thread");
    }

    #[tokio::test]
    async fn submit_prompt_keeps_completed_turn_out_of_the_verification_path() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let body = r#"{"stop":"completed","assistantText":"all green"}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        let client = DaemonClient::new(format!("http://{addr}")).expect("client");
        let (tx, rx) = std::sync::mpsc::sync_channel::<UiEvent>(4);
        submit_prompt(client, "s1".to_string(), "go".to_string(), tx).await;
        let event = rx.try_recv().expect("prompt done event");
        match event {
            UiEvent::PromptDone {
                ok,
                verification_failed,
                message,
                ..
            } => {
                assert!(ok);
                assert!(!verification_failed);
                assert_eq!(message, "all green");
            }
            other => panic!("unexpected event: {other:?}"),
        }
        server.join().expect("server thread");
    }
}
