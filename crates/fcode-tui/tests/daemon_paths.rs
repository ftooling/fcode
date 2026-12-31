// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Ids must stay inside one path segment of every daemon request.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use fcode_tui::DaemonClient;
use serde_json::json;

/// Loopback daemon that answers `{}` to everything and records `METHOD path`.
fn recording_daemon() -> (DaemonClient, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock daemon");
    let address = listener.local_addr().expect("mock address");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&requests);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            let _ = reader.read_line(&mut request);
            let mut body_len = 0;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    body_len = value.trim().parse().unwrap_or(0);
                }
            }
            let _ = reader.read_exact(&mut vec![0; body_len]);
            log.lock()
                .expect("request log")
                .push(request.trim_end_matches(" HTTP/1.1\r\n").to_string());
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            );
        }
    });
    let client = DaemonClient::new(format!("http://{address}")).expect("client");
    (client, requests)
}

/// Call every method that puts an id into the path, next to the request it
/// must send when the id encodes to `segment`.
async fn call_every_id_route(
    client: &DaemonClient,
    id: &str,
    segment: &str,
) -> Vec<(Result<(), String>, String)> {
    let session = |method: &str, route: &str| format!("{method} /api/v1/sessions/{segment}{route}");
    vec![
        (client.snapshot(id).await.map(drop), session("GET", "")),
        (
            client.delete_session(id).await.map(drop),
            session("DELETE", ""),
        ),
        (
            client.session_vertical(id).await.map(drop),
            session("GET", "/vertical"),
        ),
        (
            client.set_session_vertical(id, json!({})).await.map(drop),
            session("POST", "/vertical"),
        ),
        (
            client.session_notes(id).await.map(drop),
            session("GET", "/notes"),
        ),
        (
            client.add_session_note(id, "title", "body").await.map(drop),
            session("POST", "/notes"),
        ),
        (
            client.delete_session_note(id, "n1").await.map(drop),
            session("DELETE", "/notes/n1"),
        ),
        (
            client.delete_session_note("s1", id).await.map(drop),
            format!("DELETE /api/v1/sessions/s1/notes/{segment}"),
        ),
        (
            client.session_mcp(id).await.map(drop),
            session("GET", "/mcp"),
        ),
        (
            client.events(id, 7, 200).await.map(drop),
            session("GET", "/events?after_seq=7&limit=200"),
        ),
        (
            client.open_session_stream(id, 7).await.map(drop),
            session("GET", "/stream?after_seq=7"),
        ),
        (
            client.prompt(id, "hi").await.map(drop),
            session("POST", "/prompt"),
        ),
        (
            client.set_model(id, "m").await.map(drop),
            session("POST", "/model"),
        ),
        (
            client.rename_session(id, "t").await.map(drop),
            session("POST", "/rename"),
        ),
        (
            client.branch(id, None).await.map(drop),
            session("POST", "/branch"),
        ),
        (
            client.handoff_session(id, None).await.map(drop),
            session("POST", "/handoff"),
        ),
        (
            client.permission(id).await.map(drop),
            session("GET", "/permission"),
        ),
        (
            client.set_permission(id, "ask").await.map(drop),
            session("POST", "/permission"),
        ),
        (
            client.cancel_turn(id).await.map(drop),
            session("POST", "/cancel"),
        ),
        (
            client.resolve_approval(id, "a1", "allow").await.map(drop),
            session("POST", "/approvals"),
        ),
        (client.undo(id).await.map(drop), session("POST", "/undo")),
        (
            client.session_spend(id).await.map(drop),
            session("GET", "/spend"),
        ),
        (
            client.set_session_environment(id, "local").await.map(drop),
            session("POST", "/environment"),
        ),
        (
            client.test_provider(id).await.map(drop),
            format!("POST /api/v1/providers/{segment}/test"),
        ),
        (
            client.delete_provider(id).await.map(drop),
            format!("DELETE /api/v1/providers/{segment}"),
        ),
        (
            client.swarm(id).await.map(drop),
            format!("GET /api/v1/swarms/{segment}"),
        ),
        (
            client.panel_data(id, "p1", None, "w").await.map(drop),
            format!("GET /api/v1/verticals/{segment}/panels/p1?cwd=w"),
        ),
        (
            client.panel_data("v1", id, None, "w").await.map(drop),
            format!("GET /api/v1/verticals/v1/panels/{segment}?cwd=w"),
        ),
    ]
}

#[tokio::test]
async fn every_id_stays_in_its_own_path_segment() {
    for (id, segment) in [
        // A real id must reach the daemon unchanged.
        (
            "019b0000-0000-7000-8000-0000000000a1",
            "019b0000-0000-7000-8000-0000000000a1",
        ),
        ("a/events", "a%2Fevents"),
        ("a?limit=1", "a%3Flimit%3D1"),
        ("a#note", "a%23note"),
        ("../sessions/a", "..%2Fsessions%2Fa"),
    ] {
        let (client, requests) = recording_daemon();
        let calls = call_every_id_route(&client, id, segment).await;
        let sent = requests.lock().expect("request log").clone();
        let expected = calls
            .iter()
            .map(|(_, request)| request.clone())
            .collect::<Vec<_>>();
        assert_eq!(sent, expected, "id `{id}`");
        for (result, request) in calls {
            assert_eq!(result, Ok(()), "{request}");
        }
    }
}

#[tokio::test]
async fn dot_ids_are_refused_before_any_request() {
    // URL parsers resolve `..` and even `%2E%2E`, so encoding cannot keep
    // these inside the segment.
    for id in [".", ".."] {
        let (client, requests) = recording_daemon();
        for (result, request) in call_every_id_route(&client, id, id).await {
            assert_eq!(result, Err(format!("invalid id `{id}`")), "{request}");
        }
        let sent = requests.lock().expect("request log").clone();
        assert!(sent.is_empty(), "id `{id}` sent {sent:?}");
    }
}
