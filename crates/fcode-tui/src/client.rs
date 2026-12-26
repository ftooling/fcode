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

    /// Discover active vertical workbench packs, modes, and panels.
    pub async fn verticals(&self) -> Result<Value, String> {
        self.get("/api/v1/verticals").await
    }

    /// Read one session's active vertical state.
    pub async fn session_vertical(&self, session: &str) -> Result<Value, String> {
        self.get(&format!("/api/v1/sessions/{session}/vertical"))
            .await
    }

    /// Activate, switch, or clear a vertical/mode for one session.
    pub async fn set_session_vertical(&self, session: &str, body: Value) -> Result<Value, String> {
        self.post(&format!("/api/v1/sessions/{session}/vertical"), body)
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
            urlencode(vertical_id),
            urlencode(panel_id),
            urlencode(cwd)
        );
        if let Some(session) = session {
            path.push_str(&format!("&session_id={}", urlencode(session)));
        }
        self.get(&path).await
    }

    /// List notes for one session.
    pub async fn session_notes(&self, session: &str) -> Result<Value, String> {
        self.get(&format!("/api/v1/sessions/{session}/notes")).await
    }

    /// Add a note to one session.
    pub async fn add_session_note(
        &self,
        session: &str,
        title: &str,
        body: &str,
    ) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{session}/notes"),
            json!({"title": title, "body": body}),
        )
        .await
    }

    /// Delete one note from a session.
    pub async fn delete_session_note(&self, session: &str, note_id: &str) -> Result<Value, String> {
        self.delete(&format!("/api/v1/sessions/{session}/notes/{note_id}"))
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
        self.post(&format!("/api/v1/providers/{provider}/test"), json!({}))
            .await
    }

    /// Delete/disconnect a stored provider.
    pub async fn delete_provider(&self, provider: &str) -> Result<Value, String> {
        self.delete(&format!("/api/v1/providers/{provider}")).await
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
        self.get(&format!("/api/v1/sessions/{session}")).await
    }

    /// Live connected MCP servers and tools for a session.
    pub async fn session_mcp(&self, session: &str) -> Result<Value, String> {
        self.get(&format!("/api/v1/sessions/{session}/mcp")).await
    }

    /// Events after a sequence.
    pub async fn events(&self, session: &str, after: u64, limit: u32) -> Result<Value, String> {
        self.get(&format!(
            "/api/v1/sessions/{session}/events?after_seq={after}&limit={limit}"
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
                "{}/api/v1/sessions/{session}/stream?after_seq={after_seq}",
                self.base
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
        self.ensure_session_with_environment(cwd, model, title, permission, current, None)
            .await
    }

    /// Resolve a live session lazily and bind a new session to `environment`.
    pub async fn ensure_session_with_environment(
        &self,
        cwd: &str,
        model: &str,
        title: &str,
        permission: &str,
        current: Option<&str>,
        environment: Option<&str>,
    ) -> Result<Option<String>, String> {
        if let Some(session) = current {
            return Ok(Some(session.to_string()));
        }
        let created = self
            .create_session_with_environment(cwd, model, title, permission, environment)
            .await?;
        let session = created["session"]["id"]
            .as_str()
            .ok_or("daemon did not return a session id")?
            .to_string();
        Ok(Some(session))
    }

    /// Submit a prompt and wait for the turn outcome.
    pub async fn prompt(&self, session: &str, text: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{session}/prompt"),
            json!({"text": text}),
        )
        .await
    }

    /// Switch model without losing context.
    pub async fn set_model(&self, session: &str, model: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{session}/model"),
            json!({"model": model}),
        )
        .await
    }

    /// Rename a session.
    pub async fn rename_session(&self, session: &str, title: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{session}/rename"),
            json!({"title": title}),
        )
        .await
    }

    /// Branch a session.
    pub async fn branch(&self, session: &str, title: Option<&str>) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{session}/branch"),
            json!({"title": title}),
        )
        .await
    }

    /// Delete a session journal.
    pub async fn delete_session(&self, session: &str) -> Result<Value, String> {
        self.delete(&format!("/api/v1/sessions/{session}")).await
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
        self.get(&format!("/api/v1/sessions/{session}/permission"))
            .await
    }

    /// Set the session permission mode.
    pub async fn set_permission(&self, session: &str, mode: &str) -> Result<Value, String> {
        self.post(
            &format!("/api/v1/sessions/{session}/permission"),
            json!({"mode": mode}),
        )
        .await
    }

    /// Cancel the active turn.
    pub async fn cancel_turn(&self, session: &str) -> Result<Value, String> {
        self.post(&format!("/api/v1/sessions/{session}/cancel"), json!({}))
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
            &format!("/api/v1/sessions/{session}/approvals"),
            json!({"approval_id": approval_id, "decision": decision}),
        )
        .await
    }

    /// Revert the newest checkpointed turn.
    pub async fn undo(&self, session: &str) -> Result<Value, String> {
        self.post(&format!("/api/v1/sessions/{session}/undo"), json!({}))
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
        self.get(&format!("/api/v1/swarms/{id}")).await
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
        self.get(&format!("/api/v1/sessions/{session_id}/spend"))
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
            &format!("/api/v1/sessions/{session}/environment"),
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
    /// Declarative vertical panel rows.
    Panels(Vec<String>),
    /// Per-session notes object.
    Notes(Value),
    /// Session vertical activation object.
    SessionVertical(Value),
    /// Discovered vertical packs object.
    Verticals(Value),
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
    /// Fatal poller error.
    Error(String),
}

/// Deliver one UI event without ever blocking the render loop.
///
/// The channel is bounded: snapshots are coalesced and, under extreme
/// backpressure, a non-critical event is dropped rather than growing memory
/// without bound. Terminal prompt results retry a few frames first.
pub async fn push_event(tx: &std::sync::mpsc::SyncSender<UiEvent>, event: UiEvent) -> bool {
    use std::sync::mpsc::TrySendError;
    match tx.try_send(event) {
        Ok(()) => true,
        Err(TrySendError::Full(mut event)) => {
            for _ in 0..4 {
                tokio::time::sleep(Duration::from_millis(5)).await;
                match tx.try_send(event) {
                    Ok(()) => return true,
                    Err(TrySendError::Full(returned)) => event = returned,
                    Err(TrySendError::Disconnected(_)) => return false,
                }
            }
            false
        }
        Err(TrySendError::Disconnected(_)) => false,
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
            if let Some(session) = selected.clone() {
                stream_task = Some(tokio::spawn(stream_session_deltas(
                    client.clone(),
                    session,
                    selected_generation,
                    u64::MAX,
                    tx.clone(),
                )));
            }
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
        if tx.send(UiEvent::Snapshot(Box::new(snapshot))).is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(650)).await;
    }
}

/// Follow live session SSE deltas and forward incremental assistant text.
///
/// Reconnects with a short backoff while the session stays selected. Durable
/// events remain owned by the poller; this task only forwards ephemeral deltas.
pub async fn stream_session_deltas(
    client: DaemonClient,
    session: String,
    generation: u64,
    mut after_seq: u64,
    tx: std::sync::mpsc::SyncSender<UiEvent>,
) {
    loop {
        if let Ok(mut response) = client.open_session_stream(&session, after_seq).await {
            let mut decoder = fcode_provider::SseStreamDecoder::new();
            while let Ok(Some(chunk)) = response.chunk().await {
                let Ok(events) = decoder.feed(&chunk) else {
                    break;
                };
                let mut disconnected = false;
                for event in events {
                    let Ok(payload) = serde_json::from_str::<Value>(&event.data) else {
                        continue;
                    };
                    match event.event.as_deref() {
                        Some("delta") => {
                            if payload["session_id"].as_str() != Some(session.as_str()) {
                                continue;
                            }
                            let text = payload["text"].as_str().unwrap_or("").to_string();
                            let reasoning = payload["reasoning"]
                                .as_str()
                                .filter(|value| !value.is_empty())
                                .map(str::to_string);
                            if text.is_empty() && reasoning.is_none() {
                                continue;
                            }
                            let sent = push_event(
                                &tx,
                                UiEvent::AssistantDelta {
                                    session: session.clone(),
                                    generation,
                                    text,
                                    reasoning,
                                },
                            )
                            .await;
                            if !sent {
                                disconnected = true;
                                break;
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
                if disconnected {
                    return;
                }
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
            let message = outcome["assistantText"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| stop.to_string());
            push_event(
                &tx,
                UiEvent::PromptDone {
                    ok,
                    paused,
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
                    text,
                    reasoning,
                } = event
                {
                    assert_eq!(session, "s1");
                    assert_eq!(generation, 7);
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
}
