// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Ids and other values must stay in their own part of every request the
//! `fcode` CLI sends to the daemon.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::json;

/// Loopback daemon that records every request except health checks. Its
/// answers name `id` wherever the CLI reads an id back.
fn recording_daemon(id: &str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock daemon");
    let url = format!("http://{}", listener.local_addr().expect("mock address"));
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&requests);
    let id = id.to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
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

            let target = line.trim_end().trim_end_matches(" HTTP/1.1");
            let request = describe(target);
            let mut log = log.lock().expect("request log");
            // `memory prune` lists again until a round has nothing to delete.
            let pruned = log.iter().any(|sent| sent.starts_with("DELETE "));
            if request != "GET /healthz" {
                log.push(request);
            }
            drop(log);
            let body = json!({
                "session": { "id": id },
                "swarmId": id,
                "status": "completed",
                "items": if pruned { json!([]) } else { json!([{ "id": id }]) },
                "diff": { "patch": "", "patch_digest": "d1" },
            })
            .to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, requests)
}

/// `METHOD path key=value ...`: the path as sent, the query decoded, so a
/// value that leaks into another parameter reads differently.
fn describe(target: &str) -> String {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    url::form_urlencoded::parse(query.as_bytes()).fold(path.to_string(), |request, (key, value)| {
        format!("{request} {key}={value}")
    })
}

struct Run {
    /// Requests sent, with the working directory shown as `{cwd}`.
    sent: Vec<String>,
    success: bool,
    stderr: String,
}

/// Run `fcode` against a fresh mock daemon.
fn run_fcode(args: &[&str], id: &str) -> Run {
    let (url, requests) = recording_daemon(id);
    let home = tempfile::tempdir().expect("tempdir");
    // Linked into its own folder, `fcode` has no sibling `fcode-daemon` or
    // `fcode-tui` to start.
    let built = Path::new(env!("CARGO_BIN_EXE_fcode"));
    let bin = tempfile::tempdir_in(built.parent().expect("target dir")).expect("bin dir");
    let fcode = bin.path().join(built.file_name().expect("fcode file name"));
    std::fs::hard_link(built, &fcode).expect("link fcode");
    let output = Command::new(&fcode)
        .args(args.iter().map(|arg| arg.replace("{id}", id)))
        .current_dir(home.path())
        .env("FCODE_DAEMON_URL", url)
        .env("FCODE_DATA_DIR", home.path().join("data"))
        .env("FCODE_CONFIG_DIR", home.path().join("config"))
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("NO_PROXY", "127.0.0.1")
        .stdin(Stdio::null())
        .output()
        .expect("run fcode");
    let cwd = dunce::canonicalize(home.path()).expect("canonical cwd");
    let cwd = format!("cwd={}", cwd.display());
    let sent = requests
        .lock()
        .expect("request log")
        .iter()
        .map(|request| request.replace(&cwd, "cwd={cwd}"))
        .collect();
    Run {
        sent,
        success: output.status.success(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

struct Case {
    args: &'static [&'static str],
    /// Requests sent before the id is used in a path.
    before: &'static [&'static str],
    /// Requests that carry the id, and any that follow them.
    with_id: &'static [&'static str],
}

const fn typed(args: &'static [&'static str], with_id: &'static [&'static str]) -> Case {
    Case {
        args,
        before: &[],
        with_id,
    }
}

/// Every command that puts an id into a daemon path. `{id}` marks the id.
const CASES: &[Case] = &[
    typed(
        &["providers", "delete", "{id}"],
        &["DELETE /api/v1/providers/{id}"],
    ),
    typed(
        &["providers", "test", "{id}"],
        &["POST /api/v1/providers/{id}/test"],
    ),
    typed(
        &["providers", "test", "{id}", "k1"],
        &["POST /api/v1/providers/{id}/keys/k1/test"],
    ),
    typed(
        &["providers", "test", "p1", "{id}"],
        &["POST /api/v1/providers/p1/keys/{id}/test"],
    ),
    typed(
        &["automations", "run", "{id}"],
        &["POST /api/v1/automations/{id}/run"],
    ),
    typed(&["attach", "{id}"], &["GET /api/v1/sessions/{id}"]),
    typed(
        &["plugins", "enable", "{id}"],
        &["POST /api/v1/plugins/{id}/enable"],
    ),
    typed(
        &["plugins", "disable", "{id}"],
        &["POST /api/v1/plugins/{id}/disable"],
    ),
    typed(
        &["plugins", "reload", "{id}"],
        &["POST /api/v1/plugins/{id}/reload"],
    ),
    typed(
        &["plugins", "run", "{id}", "greet"],
        &["POST /api/v1/plugins/{id}/execute"],
    ),
    typed(
        &["notes", "list", "--session", "{id}"],
        &["GET /api/v1/sessions/{id}/notes"],
    ),
    typed(
        &["notes", "add", "{id}", "title"],
        &["POST /api/v1/sessions/{id}/notes"],
    ),
    typed(
        &["notes", "delete", "{id}", "n1"],
        &["DELETE /api/v1/sessions/{id}/notes/n1"],
    ),
    typed(
        &["notes", "delete", "s1", "{id}"],
        &["DELETE /api/v1/sessions/s1/notes/{id}"],
    ),
    typed(
        &["notes", "export", "{id}"],
        &["GET /api/v1/sessions/{id}/notes/export"],
    ),
    typed(
        &["worktree", "inspect", "{id}"],
        &["GET /api/v1/worktrees/{id} cwd={cwd}"],
    ),
    typed(
        &["worktree", "diff", "{id}"],
        &["GET /api/v1/worktrees/{id}/diff cwd={cwd}"],
    ),
    typed(
        &["worktree", "apply", "{id}", "--digest", "d1", "--yes"],
        &[
            "GET /api/v1/worktrees/{id}/diff cwd={cwd}",
            "POST /api/v1/worktrees/{id}/apply",
        ],
    ),
    typed(
        &["worktree", "remove", "{id}"],
        &["DELETE /api/v1/worktrees/{id} cwd={cwd} force=false"],
    ),
    // These ids come back from the daemon.
    Case {
        args: &["run", "--model", "m", "hi"],
        before: &["POST /api/v1/sessions"],
        with_id: &[
            "POST /api/v1/sessions/{id}/prompt",
            "GET /api/v1/sessions/{id}/events after_seq=0 limit=200",
            "GET /api/v1/sessions/{id}",
            "GET /api/v1/sessions/{id}/spend",
        ],
    },
    Case {
        args: &["swarm", "hi"],
        before: &["POST /api/v1/swarms"],
        with_id: &["GET /api/v1/swarms/{id}"],
    },
    Case {
        args: &["memory", "prune", "--yes"],
        before: &["GET /api/v1/memory layer=working limit=500"],
        with_id: &[
            "DELETE /api/v1/memory/{id}",
            "GET /api/v1/memory layer=working limit=500",
        ],
    },
];

#[test]
fn every_id_stays_in_its_own_path_segment() {
    let mut wrong = Vec::new();
    for (id, segment) in [
        // A real id must reach the daemon unchanged.
        (
            "019b0000-0000-7000-8000-0000000000a1",
            "019b0000-0000-7000-8000-0000000000a1",
        ),
        ("../sessions/a?b#c", "..%2Fsessions%2Fa%3Fb%23c"),
    ] {
        for case in CASES {
            let Run {
                mut sent,
                success,
                stderr,
            } = run_fcode(case.args, id);
            // `run` polls events while the prompt is in flight.
            sent.dedup_by(|next, last| next == last && next.contains("/events "));
            // `attach` ends by starting the TUI, which is not there.
            let finished = if case.args[0] == "attach" {
                stderr.contains("cannot start fcode-tui")
            } else {
                success
            };
            let expected = case
                .before
                .iter()
                .chain(case.with_id)
                .map(|request| request.replace("{id}", segment))
                .collect::<Vec<_>>();
            if sent != expected || !finished {
                wrong.push(format!(
                    "{:?} with id `{id}`\n  sent     {sent:?}\n  expected {expected:?}\n  stderr   {stderr}",
                    case.args
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn dot_ids_are_refused_before_they_reach_a_path() {
    // URL parsers resolve `..` and even `%2E%2E`, so encoding cannot keep
    // these inside the segment.
    let mut wrong = Vec::new();
    for id in [".", ".."] {
        for case in CASES {
            let Run {
                sent,
                success,
                stderr,
            } = run_fcode(case.args, id);
            if sent != case.before || success || !stderr.contains(&format!("invalid id `{id}`")) {
                wrong.push(format!(
                    "{:?} with id `{id}`\n  sent     {sent:?}\n  expected {:?}\n  stderr   {stderr}",
                    case.args, case.before
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_memory_layer_reaches_the_daemon_as_typed() {
    // Cut short at `#` or `&`, an unknown layer would name a real one, and
    // `prune` would delete it.
    for layer in ["semantic", "semantic#old", "semantic&x=1"] {
        let list = run_fcode(&["memory", "list", layer], "m1");
        assert_eq!(
            list.sent,
            [format!("GET /api/v1/memory layer={layer} limit=200")]
        );
        let prune = run_fcode(&["memory", "prune", "--layer", layer, "--yes"], "m1");
        let page = format!("GET /api/v1/memory layer={layer} limit=500");
        assert_eq!(
            prune.sent,
            [page.as_str(), "DELETE /api/v1/memory/m1", page.as_str()]
        );
    }
}
