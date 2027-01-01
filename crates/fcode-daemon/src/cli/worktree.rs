// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;
use std::io::Write as _;

#[derive(Debug, Default)]
struct WorktreeArgs {
    positionals: Vec<String>,
    cwd: Option<PathBuf>,
    base: Option<String>,
    json: bool,
    yes: bool,
    force: bool,
    output: Option<PathBuf>,
    digest: Option<String>,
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
            "--digest" => {
                parsed.digest = Some(iter.next().ok_or("--digest requires a patch digest")?);
            }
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
            other if other.starts_with("--digest=") => {
                parsed.digest = Some(other["--digest=".len()..].to_string());
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown worktree option `{other}`"));
            }
            other => parsed.positionals.push(other.to_string()),
        }
    }
    Ok(parsed)
}

fn check_reviewed_digest(
    name: &str,
    expected: Option<&str>,
    current_digest: &str,
) -> Result<(), String> {
    if let Some(expected) = expected
        && expected != current_digest
    {
        return Err(format!(
            "worktree `{name}` changed since review (expected {expected}, found {current_digest}); re-review the diff before applying"
        ));
    }
    Ok(())
}

/// `--yes` must approve exactly the patch the reviewer saw. Without
/// `--digest` the CLI would fetch whatever patch is current at apply time and
/// approve that, so a patch produced after the review would be applied under
/// the user's approval. The check runs before the daemon is contacted, with
/// identical behavior in text and JSON modes.
fn check_approval_digest(yes: bool, digest: Option<&str>) -> Result<(), String> {
    if yes && digest.map(str::trim).is_none_or(str::is_empty) {
        return Err(
            "--yes must name the reviewed patch: pass --digest <patch digest> reported by `fcode worktree diff`"
                .to_string(),
        );
    }
    Ok(())
}

fn patch_output_bytes(diff: &Value) -> Result<Vec<u8>, String> {
    if let Some(encoded) = diff.get("patch_base64").and_then(Value::as_str) {
        use base64::Engine as _;
        return base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| format!("invalid patch_base64 in daemon response: {error}"));
    }
    diff.get("patch")
        .and_then(Value::as_str)
        .map(|patch| patch.as_bytes().to_vec())
        .ok_or_else(|| "daemon response does not include a patch".to_string())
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
    if let Some(digest) = diff["patch_digest"].as_str()
        && !digest.is_empty()
    {
        println!("patch digest {digest}");
    }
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
    for entry in skipped_untracked_entries(diff) {
        println!("excluded from patch (not a regular file): {entry}");
    }
}

/// Untracked entries the daemon excluded from the patch because they are not
/// regular files (embedded repositories, directory symlinks). The review must
/// never hide them behind an empty patch.
fn skipped_untracked_entries(diff: &Value) -> Vec<String> {
    diff["skipped_untracked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.as_str())
        .map(str::to_string)
        .collect()
}

/// Notices for excluded entries in `patch` output. `patch` writes only the raw
/// patch bytes (to stdout or `--output`), so the `print_diff` notice is not
/// shown there; an export whose changes were all non-regular files would look
/// complete otherwise. Notices go to stderr so a patch piped to `git apply`
/// stays byte-exact.
fn skipped_untracked_notices(diff: &Value) -> Vec<String> {
    skipped_untracked_entries(diff)
        .into_iter()
        .map(|entry| format!("warning: excluded from patch (not a regular file): {entry}"))
        .collect()
}

fn warn_skipped_untracked(diff: &Value) {
    for notice in skipped_untracked_notices(diff) {
        eprintln!("{notice}");
    }
}

/// Lifecycle-aware status label: stale, detached, or unreadable worktrees are
/// not established clean by `dirty=false`, so the state wins.
fn inspection_status(worktree: &Value) -> String {
    let state = worktree["state"].as_str().unwrap_or("ready");
    if state != "ready" {
        return state.to_string();
    }
    if worktree["dirty"].as_bool().unwrap_or(false) {
        "dirty".to_string()
    } else {
        "clean".to_string()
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
                    let status = match worktree["state"].as_str() {
                        Some(state) if state != "ready" => state,
                        _ if worktree["dirty"].as_bool().unwrap_or(false) => "dirty",
                        _ => "clean",
                    };
                    println!(
                        "{}  {}  {}  {}",
                        worktree["name"].as_str().unwrap_or(""),
                        worktree["branch"].as_str().unwrap_or(""),
                        status,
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
                    path_segment(name)?,
                    urlencode(&cwd.to_string_lossy())
                ))
                .await?;
            if parsed.json {
                print_json(&inspected)?;
            } else if let Some(worktree) = inspected.get("worktree") {
                println!(
                    "worktree {} · {} · {}",
                    worktree["name"].as_str().unwrap_or(""),
                    worktree["branch"].as_str().unwrap_or(""),
                    worktree["path"].as_str().unwrap_or("")
                );
                println!(
                    "status {} · head {} · staged {} · unstaged {} · untracked {}",
                    inspection_status(worktree),
                    worktree["head"].as_str().unwrap_or(""),
                    worktree["staged"].as_bool().unwrap_or(false),
                    worktree["unstaged"].as_bool().unwrap_or(false),
                    worktree["untracked"].as_bool().unwrap_or(false)
                );
                if let Some(error) = worktree["error"].as_str().filter(|error| !error.is_empty()) {
                    println!("error {error}");
                }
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
                    path_segment(name)?,
                    urlencode(&cwd.to_string_lossy())
                ))
                .await?;
            if parsed.json {
                print_json(&response)?;
                return Ok(());
            }
            let diff = &response["diff"];
            if command == "patch" {
                warn_skipped_untracked(diff);
                if let Some(output) = parsed.output {
                    let bytes = patch_output_bytes(diff)?;
                    std::fs::write(&output, bytes)
                        .map_err(|error| format!("write {}: {error}", output.display()))?;
                    println!("wrote patch from worktree {name} to {}", output.display());
                } else {
                    let bytes = patch_output_bytes(diff)?;
                    std::io::stdout()
                        .write_all(&bytes)
                        .map_err(|error| format!("write patch to stdout: {error}"))?;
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
            check_approval_digest(parsed.yes, parsed.digest.as_deref())?;
            let api = ensure_daemon().await?;
            let cwd_text = cwd.to_string_lossy().to_string();
            let response = api
                .get(&format!(
                    "/api/v1/worktrees/{}/diff?cwd={}",
                    path_segment(name)?,
                    urlencode(&cwd_text)
                ))
                .await?;
            let current_digest = response["diff"]["patch_digest"]
                .as_str()
                .unwrap_or("")
                .to_string();
            check_reviewed_digest(name, parsed.digest.as_deref(), &current_digest)?;
            if !parsed.yes {
                if !parsed.json {
                    print_diff(&response["diff"]);
                }
                return Err(format!(
                    "refusing to apply worktree `{name}` without explicit human approval; review the diff and pass --digest <patch digest> --yes"
                ));
            }
            let applied = api
                .post(
                    &format!("/api/v1/worktrees/{}/apply", path_segment(name)?),
                    json!({"cwd": cwd_text, "approved": true, "patch_digest": current_digest}),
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
                    path_segment(name)?,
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

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    #[test]
    fn diff_review_lists_entries_excluded_from_patch() {
        let diff = json!({"patch": "", "skipped_untracked": ["embedded", "dirlink"]});
        assert_eq!(
            skipped_untracked_entries(&diff),
            vec!["embedded".to_string(), "dirlink".to_string()]
        );
        assert!(skipped_untracked_entries(&json!({"patch": ""})).is_empty());
    }

    #[test]
    fn patch_export_notices_every_excluded_entry() {
        let diff = json!({"patch": "", "skipped_untracked": ["embedded", "dirlink"]});
        let notices = skipped_untracked_notices(&diff);
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices[0].starts_with("warning:"), "{}", notices[0]);
        assert!(notices[0].contains("embedded"), "{}", notices[0]);
        assert!(notices[1].contains("dirlink"), "{}", notices[1]);
        assert!(skipped_untracked_notices(&json!({"patch": ""})).is_empty());
    }

    #[test]
    fn inspection_status_never_labels_uninspectable_worktrees_clean() {
        assert_eq!(
            inspection_status(&json!({"state": "stale", "dirty": false})),
            "stale"
        );
        assert_eq!(
            inspection_status(&json!({"state": "unreadable", "dirty": false})),
            "unreadable"
        );
        assert_eq!(
            inspection_status(&json!({"state": "detached", "dirty": false})),
            "detached"
        );
        assert_eq!(
            inspection_status(&json!({"state": "ready", "dirty": false})),
            "clean"
        );
        assert_eq!(
            inspection_status(&json!({"state": "ready", "dirty": true})),
            "dirty"
        );
    }

    #[test]
    fn parse_args_reads_digest_and_approval_options() {
        let parsed = parse_args(vec![
            "lane".to_string(),
            "--digest".to_string(),
            "sha256:abc".to_string(),
            "--yes".to_string(),
            "--force".to_string(),
            "--output=lint.patch".to_string(),
            "--base".to_string(),
            "HEAD~1".to_string(),
            "--json".to_string(),
        ])
        .expect("parse");
        assert_eq!(parsed.positionals, vec!["lane"]);
        assert_eq!(parsed.digest.as_deref(), Some("sha256:abc"));
        assert!(parsed.yes);
        assert!(parsed.force);
        assert!(parsed.json);
        assert_eq!(parsed.output, Some(PathBuf::from("lint.patch")));
        assert_eq!(parsed.base.as_deref(), Some("HEAD~1"));

        let inline = parse_args(vec!["--digest=sha256:def".to_string()]).expect("inline digest");
        assert_eq!(inline.digest.as_deref(), Some("sha256:def"));
        assert!(parse_args(vec!["--digest".to_string()]).is_err());
        assert!(parse_args(vec!["--unknown".to_string()]).is_err());
    }

    #[test]
    fn apply_digest_guard_rejects_changed_review_and_accepts_match() {
        check_reviewed_digest("lane", None, "sha256:new").expect("no expected digest");
        check_reviewed_digest("lane", Some("sha256:same"), "sha256:same").expect("matching");
        let error = check_reviewed_digest("lane", Some("sha256:old"), "sha256:new")
            .expect_err("changed digest must fail");
        assert!(error.contains("changed since review"), "{error}");
        assert!(error.contains("sha256:old"), "{error}");
        assert!(error.contains("sha256:new"), "{error}");
    }

    #[test]
    fn apply_yes_without_reviewed_digest_is_rejected_in_text_and_json_modes() {
        for args in [
            vec!["lane".to_string(), "--yes".to_string()],
            vec![
                "lane".to_string(),
                "--yes".to_string(),
                "--json".to_string(),
            ],
            vec!["lane".to_string(), "--approve".to_string()],
            vec![
                "lane".to_string(),
                "--approve".to_string(),
                "--json".to_string(),
            ],
            vec![
                "lane".to_string(),
                "--yes".to_string(),
                "--digest=".to_string(),
            ],
            vec![
                "lane".to_string(),
                "--yes".to_string(),
                "--digest".to_string(),
                "   ".to_string(),
                "--json".to_string(),
            ],
        ] {
            let parsed = parse_args(args).expect("parse");
            let error = check_approval_digest(parsed.yes, parsed.digest.as_deref())
                .expect_err("--yes without --digest must be refused before the apply request");
            assert!(error.contains("--digest"), "{error}");
        }
        check_approval_digest(false, None).expect("review flow without --yes");
        check_approval_digest(true, Some("sha256:reviewed")).expect("bound approval");
    }

    #[test]
    fn apply_stale_reviewed_digest_is_rejected_in_text_and_json_modes() {
        for mode in [None, Some("--json")] {
            let mut args = vec![
                "lane".to_string(),
                "--yes".to_string(),
                "--digest".to_string(),
                "sha256:old".to_string(),
            ];
            if let Some(flag) = mode {
                args.push(flag.to_string());
            }
            let parsed = parse_args(args).expect("parse");
            check_approval_digest(parsed.yes, parsed.digest.as_deref()).expect("digest present");
            let error = check_reviewed_digest("lane", parsed.digest.as_deref(), "sha256:new")
                .expect_err("stale digest must be refused before apply");
            assert!(error.contains("changed since review"), "{error}");
            assert!(error.contains("sha256:old"), "{error}");
            assert!(error.contains("sha256:new"), "{error}");
        }
    }

    #[test]
    fn patch_output_uses_exact_base64_bytes_over_lossy_display_text() {
        let raw = vec![b'c', b'a', b'f', 0xe9, b'\n'];
        let diff = json!({
            "patch": "caf\u{fffd}\n",
            "patch_base64": STANDARD.encode(&raw),
        });
        assert_eq!(patch_output_bytes(&diff).expect("decode"), raw);

        let fallback = json!({"patch": "plain\n"});
        assert_eq!(patch_output_bytes(&fallback).expect("fallback"), b"plain\n");
        let invalid = json!({"patch_base64": "not base64!"});
        assert!(patch_output_bytes(&invalid).is_err());
    }
}
