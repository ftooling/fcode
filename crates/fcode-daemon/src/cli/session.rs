// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;

struct RunOptions {
    prompt: String,
    cwd: PathBuf,
    model: String,
    json: bool,
}

fn parse_run(mut args: Vec<String>) -> Result<RunOptions, String> {
    let mut cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut model = std::env::var("FCODE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string());
    let mut json = false;
    let mut prompt = Vec::new();
    let mut iter = args.drain(..);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--cwd" => {
                cwd = PathBuf::from(iter.next().ok_or("--cwd requires a path")?);
            }
            "--model" => model = iter.next().ok_or("--model requires a route")?,
            "--json" => json = true,
            other if other.starts_with("--") => {
                return Err(format!("unknown run option `{other}`"));
            }
            other => prompt.push(other.to_string()),
        }
    }
    if prompt.is_empty() {
        return Err("run requires a prompt".to_string());
    }
    let cwd = dunce::canonicalize(&cwd).map_err(|error| format!("cwd: {error}"))?;
    Ok(RunOptions {
        prompt: prompt.join(" "),
        cwd,
        model,
        json,
    })
}

pub(super) async fn cmd_run(args: Vec<String>) -> Result<(), String> {
    let options = parse_run(args)?;
    let api = ensure_daemon().await?;
    let model = resolve_model(&api, &options.model).await?;
    let created = api
        .post(
            "/api/v1/sessions",
            json!({
                "cwd": options.cwd.display().to_string(),
                "model": model,
                "title": truncate(&options.prompt, 60),
                "prompt": null,
            }),
        )
        .await?;
    let session = created["session"]["id"]
        .as_str()
        .ok_or("daemon did not return a session id")?
        .to_string();
    if !options.json {
        println!("fcode · {} · {}", options.cwd.display(), model);
        println!("session {session}");
    }
    let mut after = 0u64;
    let prompt_path = format!("/api/v1/sessions/{session}/prompt");
    let mut submit = Box::pin(api.post(&prompt_path, json!({"text": options.prompt})));
    let outcome = loop {
        tokio::select! {
            result = &mut submit => break result?,
            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                print_events(&api, &session, &mut after, options.json).await?;
            }
        }
    };
    print_events(&api, &session, &mut after, options.json).await?;
    let snapshot = api.get(&format!("/api/v1/sessions/{session}")).await?;
    let (reasoning, usage) = last_assistant(&snapshot);
    if options.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "sessionId": session,
                "outcome": outcome,
                "reasoning": reasoning,
                "usage": usage,
            }))
            .unwrap_or_default()
        );
    } else {
        if let Some(reasoning) = reasoning.as_deref()
            && !reasoning.trim().is_empty()
        {
            println!("\x1b[2mthinking: {}\x1b[0m", truncate(reasoning, 1200));
        }
        if let Some(text) = outcome["assistantText"].as_str() {
            println!("\n{text}");
        }
        if let Some(stop) = outcome["stop"].as_str()
            && stop != "completed"
        {
            return Err(format!("turn ended: {stop}"));
        }
    }
    Ok(())
}

async fn print_events(api: &Api, session: &str, after: &mut u64, json: bool) -> Result<(), String> {
    let events = api
        .get(&format!(
            "/api/v1/sessions/{session}/events?after_seq={after}&limit=200"
        ))
        .await?;
    let Some(events) = events["events"].as_array() else {
        return Ok(());
    };
    for event in events {
        let seq = event["seq"].as_u64().unwrap_or(*after);
        *after = (*after).max(seq);
        if json {
            continue;
        }
        let kind = &event["kind"];
        let data = &kind["data"];
        match kind["type"].as_str() {
            Some("tool_call_requested") => {
                println!(
                    "  ⚙ {} {}",
                    data["tool"].as_str().unwrap_or("tool"),
                    tool_target(data)
                );
            }
            Some("tool_call_completed") => {
                let ok = data["ok"].as_bool().unwrap_or(false);
                println!(
                    "  {} {} ({} ms)",
                    if ok { "✓" } else { "✗" },
                    truncate(data["output"].as_str().unwrap_or(""), 160),
                    data["duration_ms"].as_u64().unwrap_or(0)
                );
            }
            Some("error") => {
                eprintln!(
                    "  ! {}",
                    data["error"]["message"].as_str().unwrap_or("agent error")
                );
            }
            _ => {}
        }
    }
    Ok(())
}

fn tool_target(data: &Value) -> String {
    data["arguments"]["path"]
        .as_str()
        .or_else(|| data["arguments"]["query"].as_str())
        .or_else(|| data["arguments"]["program"].as_str())
        .unwrap_or("")
        .to_string()
}

fn last_assistant(snapshot: &Value) -> (Option<String>, Option<Value>) {
    snapshot["events"]
        .as_array()
        .and_then(|events| {
            events.iter().rev().find_map(|event| {
                if event["kind"]["type"].as_str() == Some("assistant_message") {
                    let data = &event["kind"]["data"];
                    Some((
                        data["reasoning"].as_str().map(str::to_string),
                        (!data["usage"].is_null()).then(|| data["usage"].clone()),
                    ))
                } else {
                    None
                }
            })
        })
        .unwrap_or((None, None))
}

pub(super) async fn cmd_swarm(mut args: Vec<String>) -> Result<(), String> {
    let mut cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut plan_model = None;
    let mut critic_model = None;
    let mut worker_model = None;
    let mut parallel = 2usize;
    let mut worktrees = true;
    let mut json = false;
    let mut goal = Vec::new();
    let mut iter = args.drain(..);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--cwd" => cwd = PathBuf::from(iter.next().ok_or("--cwd requires a path")?),
            "--plan-model" => {
                plan_model = Some(iter.next().ok_or("--plan-model requires a route")?)
            }
            "--critic-model" => {
                critic_model = Some(iter.next().ok_or("--critic-model requires a route")?);
            }
            "--worker-model" => {
                worker_model = Some(iter.next().ok_or("--worker-model requires a route")?);
            }
            "--parallel" => {
                parallel = iter
                    .next()
                    .ok_or("--parallel requires a number")?
                    .parse()
                    .map_err(|_| "--parallel must be a number")?;
                if !(1..=4).contains(&parallel) {
                    return Err("--parallel must be between 1 and 4".to_string());
                }
            }
            "--no-worktrees" => worktrees = false,
            "--json" => json = true,
            other if other.starts_with("--") => {
                return Err(format!("unknown swarm option `{other}`"));
            }
            other => goal.push(other.to_string()),
        }
    }
    if goal.is_empty() {
        return Err("swarm requires a goal".to_string());
    }
    let cwd = dunce::canonicalize(&cwd).map_err(|error| format!("cwd: {error}"))?;
    let api = ensure_daemon().await?;
    let started = api
        .post(
            "/api/v1/swarms",
            json!({
                "goal": goal.join(" "),
                "cwd": cwd.display().to_string(),
                "plan_model": plan_model,
                "critic_model": critic_model,
                "worker_model": worker_model,
                "max_parallel": parallel,
                "worktrees": worktrees,
            }),
        )
        .await?;
    let swarm_id = started["swarmId"]
        .as_str()
        .ok_or("daemon did not return a swarm id")?
        .to_string();
    if !json {
        println!("fcode swarm · {swarm_id}");
    }
    let mut after = 0u64;
    loop {
        let view = api.get(&format!("/api/v1/swarms/{swarm_id}")).await?;
        if let Some(events) = view["events"].as_array() {
            for event in events {
                let seq = event["seq"].as_u64().unwrap_or(after);
                if seq <= after {
                    continue;
                }
                after = seq;
                if !json {
                    print_swarm_event(event);
                }
            }
        }
        let status = view["status"].as_str().unwrap_or("running");
        if status != "running" {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&view).unwrap_or_default()
                );
            }
            if status == "completed" {
                return Ok(());
            }
            return Err(format!("swarm ended with status `{status}`"));
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

fn print_swarm_event(event: &Value) {
    let kind = &event["kind"];
    let data = &kind["data"];
    let agent = data["agent_id"]
        .as_str()
        .map(|id| id.chars().take(8).collect::<String>())
        .unwrap_or_else(|| "swarm".to_string());
    match kind["type"].as_str() {
        Some("run_started") => println!("▶ {}", data["goal"].as_str().unwrap_or("")),
        Some("agent_spawned") => println!(
            "  + [{agent}] {} · {}",
            data["role"].as_str().unwrap_or("agent"),
            data["model"].as_str().unwrap_or("")
        ),
        Some("agent_state_changed") => println!(
            "  · [{agent}] {}: {}",
            data["state"].as_str().unwrap_or(""),
            truncate(data["detail"].as_str().unwrap_or(""), 140)
        ),
        Some("plan_proposed") => println!(
            "  plan: {} atomic task(s)",
            data["tasks"].as_u64().unwrap_or(0)
        ),
        Some("route_changed") => println!(
            "  ⇄ route changed: {} → {} ({})",
            data["from"].as_str().unwrap_or(""),
            data["to"].as_str().unwrap_or(""),
            truncate(data["reason"].as_str().unwrap_or(""), 120)
        ),
        Some("critic_reviewed") => println!(
            "  critic: {} — {}",
            if data["approved"].as_bool().unwrap_or(false) {
                "approved"
            } else {
                "veto"
            },
            truncate(data["notes"].as_str().unwrap_or(""), 200)
        ),
        Some("file_touched") => {
            println!("  ⚑ {}", data["path"].as_str().unwrap_or(""));
        }
        Some("conflict_detected") => {
            println!("  !! conflict on {}", data["path"].as_str().unwrap_or(""))
        }
        Some("tool_started") => println!(
            "  ⚙ [{agent}] {} {}",
            data["tool"].as_str().unwrap_or("tool"),
            truncate(data["summary"].as_str().unwrap_or(""), 120)
        ),
        Some("agent_completed") => println!(
            "  {} [{agent}] {}",
            if data["ok"].as_bool().unwrap_or(false) {
                "✓"
            } else {
                "✗"
            },
            truncate(data["summary"].as_str().unwrap_or(""), 240)
        ),
        Some("run_completed") => println!(
            "{} {}",
            if data["ok"].as_bool().unwrap_or(false) {
                "✔"
            } else {
                "✘"
            },
            data["summary"].as_str().unwrap_or("swarm completed")
        ),
        Some("run_failed") => println!("✘ {}", data["error"].as_str().unwrap_or("swarm failed")),
        _ => {}
    }
}

pub(super) async fn cmd_sessions(_args: Vec<String>) -> Result<(), String> {
    let api = ensure_daemon().await?;
    let sessions = api.get("/api/v1/sessions").await?;
    for session in sessions["sessions"].as_array().into_iter().flatten() {
        println!(
            "{}  {:<10} {}  {}",
            &session["id"].as_str().unwrap_or("")
                [..8.min(session["id"].as_str().unwrap_or("").len())],
            session["status"].as_str().unwrap_or(""),
            session["model"].as_str().unwrap_or(""),
            session["title"].as_str().unwrap_or("")
        );
    }
    Ok(())
}

pub(super) async fn cmd_memory(mut args: Vec<String>) -> Result<(), String> {
    let Some(command) = args.first().cloned() else {
        return Err("memory requires remember|search|list|inspect|prune".to_string());
    };
    args.remove(0);
    let api = ensure_daemon().await?;
    match command.as_str() {
        "remember" => {
            let mut layer = "semantic".to_string();
            let mut content = Vec::new();
            let mut iter = args.into_iter();
            while let Some(arg) = iter.next() {
                if arg == "--layer" {
                    layer = iter.next().ok_or("--layer requires a value")?;
                } else {
                    content.push(arg);
                }
            }
            if content.is_empty() {
                return Err("memory remember requires content".to_string());
            }
            let item = api
                .post(
                    "/api/v1/memory",
                    json!({"layer": layer, "content": content.join(" ")}),
                )
                .await?;
            println!("remembered {}", item["item"]["id"].as_str().unwrap_or(""));
        }
        "search" => {
            let query = args.join(" ");
            if query.is_empty() {
                return Err("memory search requires a query".to_string());
            }
            let hits = api
                .get(&format!("/api/v1/memory/search?q={}", urlencode(&query)))
                .await?;
            for hit in hits["hits"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}",
                    hit["event"]["session_id"].as_str().unwrap_or(""),
                    truncate(
                        hit["event"]["kind"]["data"]["text"]
                            .as_str()
                            .or_else(|| hit["event"]["kind"]["data"]["error"]["message"].as_str())
                            .unwrap_or(""),
                        200
                    )
                );
            }
        }
        "list" => {
            let layer = args
                .first()
                .cloned()
                .unwrap_or_else(|| "semantic".to_string());
            let items = api
                .get(&format!("/api/v1/memory?layer={layer}&limit=200"))
                .await?;
            for item in items["items"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}  {}",
                    &item["id"].as_str().unwrap_or("")
                        [..8.min(item["id"].as_str().unwrap_or("").len())],
                    item["layer"].as_str().unwrap_or(""),
                    truncate(item["content"].as_str().unwrap_or(""), 200)
                );
            }
        }
        "inspect" => {
            let id = args.first().ok_or("memory inspect requires an id")?;
            for layer in ["working", "episodic", "semantic", "procedural"] {
                let items = api
                    .get(&format!("/api/v1/memory?layer={layer}&limit=500"))
                    .await?;
                for item in items["items"].as_array().into_iter().flatten() {
                    if item["id"].as_str() == Some(id.as_str()) {
                        println!("{}", serde_json::to_string_pretty(item).unwrap_or_default());
                        return Ok(());
                    }
                }
            }
            return Err(format!("memory item `{id}` not found"));
        }
        "prune" => {
            let layer = args
                .iter()
                .position(|arg| arg == "--layer")
                .and_then(|index| args.get(index + 1).cloned())
                .unwrap_or_else(|| "working".to_string());
            let confirmed = args.iter().any(|arg| arg == "--yes");
            if !confirmed {
                return Err(format!("refusing to delete `{layer}` memory without --yes"));
            }
            let items = api
                .get(&format!("/api/v1/memory?layer={layer}&limit=500"))
                .await?;
            let mut removed = 0;
            for item in items["items"].as_array().into_iter().flatten() {
                if let Some(id) = item["id"].as_str() {
                    api.delete(&format!("/api/v1/memory/{id}")).await?;
                    removed += 1;
                }
            }
            println!("pruned {removed} item(s) from {layer}");
        }
        other => return Err(format!("unknown memory command `{other}`")),
    }
    Ok(())
}
