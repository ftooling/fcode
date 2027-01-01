// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fcode notes` CLI: per-session notes list/add/delete/export.

use super::*;

pub(super) async fn cmd_notes(args: Vec<String>) -> Result<(), String> {
    let command = args.first().cloned().unwrap_or_else(|| "list".to_string());
    let rest = args.into_iter().skip(1).collect::<Vec<_>>();
    match command.as_str() {
        "list" | "ls" => {
            let mut session = None;
            let mut json_output = false;
            let mut iter = rest.into_iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--json" => json_output = true,
                    "--session" => {
                        session = Some(iter.next().ok_or("--session requires an id")?);
                    }
                    other => return Err(format!("unknown notes list option `{other}`")),
                }
            }
            let api = ensure_daemon().await?;
            let path = match &session {
                Some(id) => format!("/api/v1/sessions/{}/notes", path_segment(id)?),
                None => "/api/v1/notes".to_string(),
            };
            let value = api.get(&path).await?;
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?
                );
                return Ok(());
            }
            let notes = value["notes"].as_array().cloned().unwrap_or_default();
            if notes.is_empty() {
                println!("no session notes");
                return Ok(());
            }
            for note in notes {
                let title = note["title"].as_str().unwrap_or("");
                let id = note["id"].as_str().unwrap_or("");
                let session_id = note["session_id"].as_str().unwrap_or("");
                let created = note["created_at"].as_str().unwrap_or("");
                let body = note["body"].as_str().unwrap_or("");
                println!("{title}  [{created}]  session={session_id}  note={id}");
                if !body.is_empty() {
                    for line in body.lines().take(3) {
                        println!("  {line}");
                    }
                }
            }
            Ok(())
        }
        "add" => {
            let mut positionals = Vec::new();
            let mut body = String::new();
            let mut json_output = false;
            let mut iter = rest.into_iter();
            while let Some(arg) = iter.next() {
                if arg == "--body" {
                    body = iter.next().ok_or("--body requires text")?;
                } else if arg == "--json" {
                    json_output = true;
                } else if arg.starts_with("--") {
                    return Err(format!("unknown notes add option `{arg}`"));
                } else {
                    positionals.push(arg);
                }
            }
            let session = positionals
                .first()
                .cloned()
                .ok_or("usage: fcode notes add <session> <title> [--body <text>]")?;
            let title = positionals
                .get(1..)
                .map(|parts| parts.join(" "))
                .filter(|title| !title.trim().is_empty())
                .ok_or("usage: fcode notes add <session> <title> [--body <text>]")?;
            let api = ensure_daemon().await?;
            let value = api
                .post(
                    &format!("/api/v1/sessions/{}/notes", path_segment(&session)?),
                    json!({"title": title, "body": body}),
                )
                .await?;
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?
                );
            } else {
                println!(
                    "saved note {} · {}",
                    value["note"]["id"].as_str().unwrap_or(""),
                    value["note"]["title"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
        "delete" | "rm" => {
            let session = rest
                .first()
                .cloned()
                .ok_or("usage: fcode notes delete <session> <note-id>")?;
            let note_id = rest
                .get(1)
                .cloned()
                .ok_or("usage: fcode notes delete <session> <note-id>")?;
            let api = ensure_daemon().await?;
            api.delete(&format!(
                "/api/v1/sessions/{}/notes/{}",
                path_segment(&session)?,
                path_segment(&note_id)?
            ))
            .await?;
            println!("deleted note {note_id}");
            Ok(())
        }
        "export" => {
            let mut session = None;
            let mut output = None;
            let mut json_output = false;
            let mut iter = rest.into_iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--output" | "-o" => {
                        output = Some(iter.next().ok_or("--output requires a path")?);
                    }
                    "--json" => json_output = true,
                    other if other.starts_with("--") => {
                        return Err(format!("unknown notes export option `{other}`"));
                    }
                    other if session.is_none() => session = Some(other.to_string()),
                    other => return Err(format!("unexpected argument `{other}`")),
                }
            }
            let session = session.ok_or("usage: fcode notes export <session> [--output <path>]")?;
            let api = ensure_daemon().await?;
            let value = api
                .get(&format!(
                    "/api/v1/sessions/{}/notes/export",
                    path_segment(&session)?
                ))
                .await?;
            let markdown = value["markdown"].as_str().unwrap_or("");
            if let Some(path) = output {
                std::fs::write(&path, markdown)
                    .map_err(|error| format!("write {path}: {error}"))?;
                println!("exported session {session} with notes to {path}");
            } else if json_output {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?
                );
            } else {
                print!("{markdown}");
            }
            Ok(())
        }
        other => Err(format!(
            "unknown notes command `{other}`; use list, add, delete, or export"
        )),
    }
}
