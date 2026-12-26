// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;

#[derive(Debug, Default)]
struct WorktreeArgs {
    positionals: Vec<String>,
    cwd: Option<PathBuf>,
    base: Option<String>,
    json: bool,
    yes: bool,
    force: bool,
    output: Option<PathBuf>,
}

fn parse_args(args: Vec<String>) -> Result<WorktreeArgs, String> {
    let mut parsed = WorktreeArgs::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--cwd" => {
                parsed.cwd = Some(PathBuf::from(iter.next().ok_or("--cwd requires a path")?))
            }
            "--base" => parsed.base = Some(iter.next().ok_or("--base requires a revision")?),
            "--output" | "-o" => {
                parsed.output = Some(PathBuf::from(
                    iter.next().ok_or("--output requires a path")?,
                ));
            }
            "--json" => parsed.json = true,
            "--yes" | "--approve" => parsed.yes = true,
            "--force" => parsed.force = true,
            "--" => {
                parsed.positionals.extend(iter.by_ref());
                break;
            }
            other if other.starts_with("--cwd=") => {
                parsed.cwd = Some(PathBuf::from(&other["--cwd=".len()..]));
            }
            other if other.starts_with("--base=") => {
                parsed.base = Some(other["--base=".len()..].to_string());
            }
            other if other.starts_with("--output=") => {
                parsed.output = Some(PathBuf::from(&other["--output=".len()..]));
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown worktree option `{other}`"));
            }
            other => parsed.positionals.push(other.to_string()),
        }
    }
    Ok(parsed)
}

fn resolve_cwd(cwd: Option<PathBuf>) -> Result<PathBuf, String> {
    let path = match cwd {
        Some(path) => path,
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    dunce::canonicalize(&path).map_err(|error| format!("cwd `{}`: {error}", path.display()))
}

fn print_json(value: &Value) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn print_diff(diff: &Value) {
    let name = diff["name"].as_str().unwrap_or("");
    let branch = diff["branch"].as_str().unwrap_or("");
    let path = diff["path"].as_str().unwrap_or("");
    println!("worktree {name} · {branch} · {path}");
    if let Some(stat) = diff["stat"].as_str()
        && !stat.trim().is_empty()
    {
        print!("{stat}");
        if !stat.ends_with('\n') {
            println!();
        }
    }
    if let Some(patch) = diff["patch"].as_str()
        && !patch.trim().is_empty()
    {
        print!("{patch}");
        if !patch.ends_with('\n') {
            println!();
        }
    } else {
        println!("no changes");
    }
}

pub(super) async fn cmd_worktree(args: Vec<String>) -> Result<(), String> {
    let mut args = args;
    let Some(command) = args.first().cloned() else {
        return Err("worktree requires create|list|inspect|diff|patch|apply|remove".to_string());
    };
    args.remove(0);
    let parsed = parse_args(args)?;
    let cwd = resolve_cwd(parsed.cwd)?;
    match command.as_str() {
        "create" | "add" => {
            if parsed.positionals.len() > 1 {
                return Err("worktree create accepts at most one name".to_string());
            }
            let mut body = json!({"cwd": cwd.display().to_string()});
            if let Some(name) = parsed.positionals.first() {
                body["name"] = json!(name);
            }
            if let Some(base) = &parsed.base {
                body["base"] = json!(base);
            }
            let api = ensure_daemon().await?;
            let created = api.post("/api/v1/worktrees", body).await?;
            if parsed.json {
                print_json(&created)?;
            } else if let Some(worktree) = created.get("worktree") {
                println!(
                    "created worktree {} · {} · {}",
                    worktree["name"].as_str().unwrap_or(""),
                    worktree["branch"].as_str().unwrap_or(""),
                    worktree["path"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
        "list" | "ls" => {
            if !parsed.positionals.is_empty() {
                return Err("worktree list takes no positional arguments".to_string());
            }
            let api = ensure_daemon().await?;
            let listed = api
                .get(&format!(
                    "/api/v1/worktrees?cwd={}",
                    urlencode(&cwd.to_string_lossy())
                ))
                .await?;
            if parsed.json {
                print_json(&listed)?;
            } else {
                println!("repository {}", listed["repository"].as_str().unwrap_or(""));
                for worktree in listed["worktrees"].as_array().into_iter().flatten() {
                    println!(
                        "{}  {}  {}  {}",
                        worktree["name"].as_str().unwrap_or(""),
                        worktree["branch"].as_str().unwrap_or(""),
                        if worktree["dirty"].as_bool().unwrap_or(false) {
                            "dirty"
                        } else {
                            "clean"
                        },
                        worktree["path"].as_str().unwrap_or("")
                    );
                }
            }
            Ok(())
        }
        "inspect" | "status" => {
            let name = parsed
                .positionals
                .first()
                .ok_or("worktree inspect requires a name")?;
            if parsed.positionals.len() > 1 {
                return Err("worktree inspect accepts one name".to_string());
            }
            let api = ensure_daemon().await?;
            let inspected = api
                .get(&format!(
                    "/api/v1/worktrees/{}?cwd={}",
                    urlencode(name),
                    urlencode(&cwd.to_string_lossy())
                ))
                .await?;
            if parsed.json {
                print_json(&inspected)?;
            } else if let Some(worktree) = inspected.get("worktree") {
                let dirty = worktree["dirty"].as_bool().unwrap_or(false);
                println!(
                    "worktree {} · {} · {}",
                    worktree["name"].as_str().unwrap_or(""),
                    worktree["branch"].as_str().unwrap_or(""),
                    worktree["path"].as_str().unwrap_or("")
                );
                println!(
                    "status {} · head {} · staged {} · unstaged {} · untracked {}",
                    if dirty { "dirty" } else { "clean" },
                    worktree["head"].as_str().unwrap_or(""),
                    worktree["staged"].as_bool().unwrap_or(false),
                    worktree["unstaged"].as_bool().unwrap_or(false),
                    worktree["untracked"].as_bool().unwrap_or(false)
                );
                for file in worktree["changed_files"].as_array().into_iter().flatten() {
                    if let Some(file) = file.as_str() {
                        println!("  {file}");
                    }
                }
            }
            Ok(())
        }
        "diff" | "patch" => {
            let name = parsed
                .positionals
                .first()
                .ok_or_else(|| format!("worktree {command} requires a name"))?;
            if parsed.positionals.len() > 1 {
                return Err(format!("worktree {command} accepts one name"));
            }
            let api = ensure_daemon().await?;
            let response = api
                .get(&format!(
                    "/api/v1/worktrees/{}/diff?cwd={}",
                    urlencode(name),
                    urlencode(&cwd.to_string_lossy())
                ))
                .await?;
            if parsed.json {
                print_json(&response)?;
                return Ok(());
            }
            let diff = &response["diff"];
            if command == "patch" {
                let patch = diff["patch"].as_str().unwrap_or("");
                if let Some(output) = parsed.output {
                    std::fs::write(&output, patch)
                        .map_err(|error| format!("write {}: {error}", output.display()))?;
                    println!("wrote patch from worktree {name} to {}", output.display());
                } else {
                    print!("{patch}");
                    if !patch.ends_with('\n') {
                        println!();
                    }
                }
            } else {
                print_diff(diff);
            }
            Ok(())
        }
        "apply" => {
            let name = parsed
                .positionals
                .first()
                .ok_or("worktree apply requires a name")?;
            if parsed.positionals.len() > 1 {
                return Err("worktree apply accepts one name".to_string());
            }
            let api = ensure_daemon().await?;
            let cwd_text = cwd.to_string_lossy().to_string();
            if !parsed.yes {
                let response = api
                    .get(&format!(
                        "/api/v1/worktrees/{}/diff?cwd={}",
                        urlencode(name),
                        urlencode(&cwd_text)
                    ))
                    .await?;
                if !parsed.json {
                    print_diff(&response["diff"]);
                }
                return Err(format!(
                    "refusing to apply worktree `{name}` without explicit human approval; review the diff and pass --yes"
                ));
            }
            let applied = api
                .post(
                    &format!("/api/v1/worktrees/{}/apply", urlencode(name)),
                    json!({"cwd": cwd_text, "approved": true}),
                )
                .await?;
            if parsed.json {
                print_json(&applied)?;
            } else {
                println!(
                    "applied patch from worktree {} to {} (not merged; review and commit in the main workspace)",
                    name,
                    cwd.display()
                );
            }
            Ok(())
        }
        "remove" | "rm" | "delete" => {
            let name = parsed
                .positionals
                .first()
                .ok_or("worktree remove requires a name")?;
            if parsed.positionals.len() > 1 {
                return Err("worktree remove accepts one name".to_string());
            }
            let api = ensure_daemon().await?;
            let removed = api
                .delete(&format!(
                    "/api/v1/worktrees/{}?cwd={}&force={}",
                    urlencode(name),
                    urlencode(&cwd.to_string_lossy()),
                    parsed.force
                ))
                .await?;
            if parsed.json {
                print_json(&removed)?;
            } else {
                println!("removed worktree {name}");
            }
            Ok(())
        }
        other => Err(format!(
            "unknown worktree command `{other}`; expected create, list, inspect, diff, patch, apply, or remove"
        )),
    }
}
