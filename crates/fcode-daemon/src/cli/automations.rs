// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! CLI automation commands: `fcode automations` & legacy `fcode schedule`.

use serde_json::json;

use super::*;
use crate::schedule::{self, ScheduleError};

pub(super) fn schedule_error(error: ScheduleError) -> String {
    error.to_string()
}

pub(super) async fn cmd_automations(mut args: Vec<String>) -> Result<(), String> {
    let command = args.first().cloned().unwrap_or_else(|| "list".to_string());
    if !args.is_empty() {
        args.remove(0);
    }
    let path = schedule::default_schedules_path();
    match command.as_str() {
        "list" => {
            let file = schedule::load(&path).map_err(schedule_error)?;
            for job in file.jobs {
                println!(
                    "{}  {:<3}  {}  {}  {}",
                    job.id,
                    if job.enabled { "on" } else { "off" },
                    job.cron,
                    if job.title.is_empty() {
                        truncate(&job.prompt, 48)
                    } else {
                        job.title
                    },
                    job.cwd,
                );
            }
        }
        "plan" => {
            let description = args.join(" ");
            if description.trim().is_empty() {
                return Err("automations plan requires a natural-language description".to_string());
            }
            let cwd = std::env::current_dir()
                .map_err(|e| e.to_string())?
                .display()
                .to_string();
            let model = std::env::var("FCODE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string());
            if let Ok(api) = ensure_daemon().await {
                let res = api
                    .post(
                        "/api/v1/automations/plan",
                        json!({
                            "description": description,
                            "cwd": cwd,
                            "model": model,
                        }),
                    )
                    .await?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
                );
            } else {
                let draft = schedule::synthesize_draft_from_nl(&description, &cwd, &model, None)
                    .map_err(schedule_error)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&draft).map_err(|e| e.to_string())?
                );
            }
        }
        "add" => {
            let mut cron = None;
            let mut prompt = Vec::new();
            let mut cwd = std::env::current_dir()
                .map_err(|error| error.to_string())?
                .display()
                .to_string();
            let mut model =
                std::env::var("FCODE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string());
            let mut iter = args.into_iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--cwd" => cwd = iter.next().ok_or("--cwd requires a path")?,
                    "--model" => model = iter.next().ok_or("--model requires a route")?,
                    other if cron.is_none() => cron = Some(other.to_string()),
                    other => prompt.push(other.to_string()),
                }
            }
            let cron =
                cron.ok_or("schedule/automations add requires a five-field cron expression")?;
            if prompt.is_empty() {
                return Err("schedule/automations add requires a prompt".to_string());
            }
            let job = schedule::add(&path, &cron, &prompt.join(" "), &cwd, &model)
                .map_err(schedule_error)?;
            println!("{}", job.id);
        }
        "run" => {
            let id = args.first().ok_or("automations run requires a job id")?;
            let api = ensure_daemon().await?;
            let res = api
                .post(
                    &format!("/api/v1/automations/{}/run", path_segment(id)?),
                    json!({}),
                )
                .await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
            );
        }
        "remove" | "delete" => {
            let id = args.first().ok_or("automations remove requires an id")?;
            schedule::remove(&path, id).map_err(schedule_error)?;
            println!("removed {id}");
        }
        "toggle" => {
            let id = args.first().ok_or("automations toggle requires an id")?;
            let enabled = schedule::toggle(&path, id, None).map_err(schedule_error)?;
            println!("{id} -> {}", if enabled { "enabled" } else { "disabled" });
        }
        "enable" | "disable" => {
            let id = args
                .first()
                .ok_or("schedule enable/disable requires an id")?;
            schedule::set_enabled(&path, id, command == "enable").map_err(schedule_error)?;
            println!("{command}d {id}");
        }
        other => return Err(format!("unknown automations/schedule command `{other}`")),
    }
    Ok(())
}
