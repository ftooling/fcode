// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Per-session notes HTTP API and Markdown export helpers.

use std::str::FromStr;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use fcode_protocol::SessionId;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::DaemonState;

struct NotesError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl NotesError {
    fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message: message.into(),
        }
    }

    fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message: message.into(),
        }
    }
}

impl IntoResponse for NotesError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({"ok": false, "code": self.code, "message": self.message})),
        )
            .into_response()
    }
}

type NotesResult = Result<Json<Value>, NotesError>;

fn parse_session(value: &str) -> Result<SessionId, NotesError> {
    SessionId::from_str(value)
        .map_err(|error| NotesError::bad_request("invalid_session_id", error.to_string()))
}

fn map_core_error(error: fcode_core::CoreError) -> NotesError {
    match &error {
        fcode_core::CoreError::Store(fcode_memory::MemoryError::InvalidNote(message)) => {
            NotesError::bad_request("invalid_note", message.clone())
        }
        fcode_core::CoreError::Store(fcode_memory::MemoryError::SessionNotFound(_))
        | fcode_core::CoreError::SessionNotFound(_) => {
            NotesError::not_found("session_not_found", error.to_string())
        }
        _ => NotesError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "notes_failed",
            message: error.to_string(),
        },
    }
}

#[derive(Debug, Deserialize, Default)]
struct NotesQuery {
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct AddNoteBody {
    #[serde(default)]
    title: String,
    #[serde(default)]
    body: String,
}

async fn list_all_notes(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<NotesQuery>,
) -> NotesResult {
    let limit = query.limit.unwrap_or(500).clamp(1, 5000);
    let notes = state.engine.all_notes(limit).map_err(map_core_error)?;
    Ok(Json(json!({
        "ok": true,
        "count": notes.len(),
        "notes": notes,
    })))
}

async fn list_session_notes(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Query(query): Query<NotesQuery>,
) -> NotesResult {
    let session_id = parse_session(&id)?;
    let limit = query.limit.unwrap_or(500).clamp(1, 1000);
    let notes = state
        .engine
        .notes(session_id, limit)
        .map_err(map_core_error)?;
    Ok(Json(json!({
        "ok": true,
        "session_id": session_id.to_string(),
        "count": notes.len(),
        "notes": notes,
    })))
}

async fn add_session_note(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<AddNoteBody>,
) -> NotesResult {
    let session_id = parse_session(&id)?;
    let note = state
        .engine
        .add_note(session_id, &body.title, &body.body)
        .map_err(map_core_error)?;
    Ok(Json(json!({
        "ok": true,
        "note": note,
    })))
}

async fn delete_session_note(
    State(state): State<Arc<DaemonState>>,
    Path((id, note_id)): Path<(String, String)>,
) -> NotesResult {
    let session_id = parse_session(&id)?;
    let deleted = state
        .engine
        .delete_note(session_id, &note_id)
        .map_err(map_core_error)?;
    if !deleted {
        if state.engine.snapshot(session_id).is_err() {
            return Err(NotesError::not_found(
                "session_not_found",
                "session not found",
            ));
        }
        return Err(NotesError::not_found("note_not_found", "note not found"));
    }
    Ok(Json(json!({
        "ok": true,
        "session_id": session_id.to_string(),
        "note_id": note_id,
        "deleted": true,
    })))
}

/// Build a complete Markdown transcript with notes for one session.
///
/// # Errors
///
/// Returns an error string when the session is missing or the journal read fails.
pub fn export_session_markdown(
    state: &DaemonState,
    session_id: SessionId,
) -> Result<(String, String, Vec<fcode_memory::SessionNote>), String> {
    let snapshot = state
        .engine
        .snapshot(session_id)
        .map_err(|error| error.to_string())?;
    let summary = snapshot.summary;
    let mut events = Vec::new();
    let mut cursor = 0u64;
    loop {
        let page = state
            .engine
            .events(session_id, cursor, 500)
            .map_err(|error| error.to_string())?;
        if page.is_empty() {
            break;
        }
        for event in page {
            cursor = event.seq;
            events.push(event);
        }
        if events.len() >= 20_000 {
            break;
        }
    }
    let notes = state
        .engine
        .notes(session_id, 1000)
        .map_err(|error| error.to_string())?;
    let notes_markdown = fcode_memory::render_notes_markdown(session_id, &notes);
    let mut lines = vec![format!("# {}", summary.title), String::new()];
    lines.push(format!("- Session: `{}`", summary.id));
    lines.push(format!("- Workspace: `{}`", summary.cwd));
    lines.push(format!("- Model: `{}`", summary.model));
    lines.push(format!(
        "- Status: {}",
        serde_json::to_string(&summary.status).unwrap_or_default()
    ));
    lines.push(format!("- Events: {}", summary.event_count));
    lines.push(String::new());
    lines.push(notes_markdown.clone());
    lines.push(String::new());
    lines.push("## Transcript".to_string());
    lines.push(String::new());
    for event in &events {
        let kind = serde_json::to_value(&event.kind).unwrap_or(Value::Null);
        let event_type = kind.get("type").and_then(Value::as_str).unwrap_or("");
        let data = kind.get("data").cloned().unwrap_or(Value::Null);
        match event_type {
            "user_message" => {
                lines.push("### User".to_string());
                lines.push(String::new());
                lines.push(data["text"].as_str().unwrap_or("").trim().to_string());
                lines.push(String::new());
            }
            "assistant_message" => {
                lines.push("### fcode".to_string());
                lines.push(String::new());
                lines.push(data["text"].as_str().unwrap_or("").trim().to_string());
                lines.push(String::new());
            }
            "error" => {
                lines.push("### Error".to_string());
                lines.push(String::new());
                lines.push(
                    data["error"]["message"]
                        .as_str()
                        .unwrap_or("agent error")
                        .to_string(),
                );
                lines.push(String::new());
            }
            _ => {}
        }
    }
    Ok((
        lines.join("\n").trim().to_string() + "\n",
        notes_markdown,
        notes,
    ))
}

async fn export_notes(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> NotesResult {
    let session_id = parse_session(&id)?;
    let (markdown, notes_markdown, notes) = export_session_markdown(&state, session_id)
        .map_err(|error| NotesError::not_found("session_not_found", error))?;
    Ok(Json(json!({
        "ok": true,
        "session_id": session_id.to_string(),
        "count": notes.len(),
        "notes": notes,
        "notes_markdown": notes_markdown,
        "markdown": markdown,
    })))
}

/// Build the notes router.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/notes", get(list_all_notes))
        .route(
            "/api/v1/sessions/{id}/notes",
            get(list_session_notes).post(add_session_note),
        )
        .route(
            "/api/v1/sessions/{id}/notes/{note_id}",
            delete(delete_session_note),
        )
        .route("/api/v1/sessions/{id}/notes/export", get(export_notes))
}
