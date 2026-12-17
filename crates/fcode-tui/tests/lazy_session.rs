// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Lazy-session E2E: launch writes nothing; the first prompt creates one.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use fcode_tui::{AppState, DaemonClient};

fn mock_daemon() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock daemon");
    let address = listener.local_addr().expect("mock address");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buffer = [0u8; 8192];
            let read = stream.read(&mut buffer).unwrap_or(0);
            seen.lock()
                .expect("request log")
                .push(String::from_utf8_lossy(&buffer[..read]).to_string());
            let body = r#"{"session":{"id":"019b0000-0000-7000-8000-0000000000c1","title":"interactive session","model":"mock-alpha/model-fast","cwd":"/workspace/fcode"}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://{address}"), requests)
}

#[tokio::test]
async fn launch_is_a_draft_and_first_message_creates_the_only_session() {
    let (base, requests) = mock_daemon();
    let client = DaemonClient::new(base).expect("client");

    // Launch: no session is selected or persisted.
    let mut state = AppState {
        workspace: "/workspace/fcode".to_string(),
        model: "mock-alpha/model-fast".to_string(),
        ..AppState::default()
    };
    state.start_draft();
    assert!(state.session.is_none(), "launch must stay a draft");
    assert_eq!(state.session_status, "draft");
    assert!(
        requests.lock().expect("requests").is_empty(),
        "launch must not POST a session"
    );

    // First prompt: resolve a live session.
    let session = client
        .ensure_session(
            &state.workspace,
            &state.model,
            "interactive session",
            "ask",
            state.session.as_deref(),
        )
        .await
        .expect("ensure session")
        .expect("session id");
    assert_eq!(session, "019b0000-0000-7000-8000-0000000000c1");

    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 1, "exactly one session POST");
    let request = &requests[0];
    assert!(request.starts_with("POST /api/v1/sessions "), "{request}");
    assert!(request.contains("\"prompt\":null"), "{request}");
    assert!(request.contains("\"permission\":\"ask\""), "{request}");

    state.switch_session(session);
    assert!(state.session.is_some(), "first message binds the session");
}

#[tokio::test]
async fn explicit_resume_never_posts_an_empty_session() {
    // Nothing listens here. A resume must not touch the daemon at all.
    let client = DaemonClient::new("http://127.0.0.1:9").expect("client");
    let session = client
        .ensure_session(
            "/workspace/fcode",
            "mock-alpha/model-fast",
            "interactive session",
            "ask",
            Some("existing-session"),
        )
        .await
        .expect("resume");
    assert_eq!(session.as_deref(), Some("existing-session"));
}
