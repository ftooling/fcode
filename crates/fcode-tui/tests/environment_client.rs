// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Environment sync and remote-browse client contract coverage.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use fcode_tui::DaemonClient;

#[derive(Debug, Clone)]
struct Seen {
    request_line: String,
    body: String,
}

fn mock_daemon(responses: Vec<(u16, &'static str)>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock daemon");
    let address = listener.local_addr().expect("mock address");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    thread::spawn(move || {
        for (status, body) in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let read = stream.read(&mut chunk).unwrap_or(0);
                if read == 0 {
                    break;
                }
                buffer.extend_from_slice(&chunk[..read]);
                let Some(header_end) = buffer
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|position| position + 4)
                else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&buffer[..header_end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                if buffer.len() >= header_end + content_length {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&buffer).to_string();
            let (head, request_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
            log.lock().expect("request log").push(Seen {
                request_line: head.lines().next().unwrap_or("").to_string(),
                body: request_body.to_string(),
            });
            let reason = if status == 200 { "OK" } else { "Not Found" };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://{address}"), seen)
}

#[tokio::test]
async fn environment_routes_use_contract_payloads_and_encoded_query() {
    let (base, seen) = mock_daemon(vec![
        (200, r#"{"id":"ssh:dev"}"#),
        (200, r#"{"environment_id":"ssh:dev"}"#),
        (
            200,
            r#"{"env":"ssh:dev","cwd":"/srv/app dir","parent":"/srv","entries":[]}"#,
        ),
    ]);
    let client = DaemonClient::new(base).expect("client");

    client
        .set_active_environment("ssh:dev")
        .await
        .expect("active environment");
    client
        .set_session_environment("sess-1", "ssh:dev")
        .await
        .expect("session environment");
    let browse = client
        .browse_environment("ssh:dev", "/srv/app dir")
        .await
        .expect("browse environment");
    assert_eq!(browse["cwd"], "/srv/app dir");

    let seen = seen.lock().expect("requests");
    assert_eq!(seen.len(), 3, "one request per client call");
    assert!(
        seen[0]
            .request_line
            .starts_with("POST /api/v1/environments/active "),
        "{}",
        seen[0].request_line
    );
    assert!(
        seen[0].body.contains(r#""id":"ssh:dev""#),
        "{}",
        seen[0].body
    );
    assert!(
        seen[1]
            .request_line
            .starts_with("POST /api/v1/sessions/sess-1/environment "),
        "{}",
        seen[1].request_line
    );
    assert!(
        seen[1].body.contains(r#""environment_id":"ssh:dev""#),
        "{}",
        seen[1].body
    );
    assert!(
        seen[2]
            .request_line
            .starts_with("GET /api/v1/environments/browse?env=ssh%3Adev&path=%2Fsrv%2Fapp%20dir "),
        "{}",
        seen[2].request_line
    );
}

#[tokio::test]
async fn environment_sync_surfaces_404_so_callers_can_degrade_gracefully() {
    let (base, _seen) = mock_daemon(vec![(404, r#"{"error":"not found"}"#)]);
    let client = DaemonClient::new(base).expect("client");
    let error = client
        .set_active_environment("ssh:dev")
        .await
        .expect_err("older daemons return 404");
    assert!(error.contains("daemon HTTP 404"), "{error}");
}
