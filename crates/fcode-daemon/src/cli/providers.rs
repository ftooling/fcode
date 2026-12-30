// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;

pub(super) async fn cmd_models(_args: Vec<String>) -> Result<(), String> {
    let api = ensure_daemon().await?;
    let models = api.get("/api/v1/models").await?;
    println!(
        "allowlist revision {} · ready providers: {}",
        models["allowlist_revision"].as_str().unwrap_or("?"),
        models["ready_providers"]
            .as_array()
            .map(|items| items
                .iter()
                .filter_map(|item| item.as_str())
                .collect::<Vec<_>>()
                .join(", "))
            .unwrap_or_default()
    );
    if let Some(items) = models["models"].as_array() {
        for model in items {
            println!(
                "{} {}  {}",
                if model["ready"].as_bool().unwrap_or(false) {
                    "●"
                } else {
                    "○"
                },
                model["route"].as_str().unwrap_or(""),
                model["capability"].as_str().unwrap_or("")
            );
        }
    }
    let catalog = ProviderCatalog::builtin().map_err(|error| error.to_string())?;
    let builtin_routes = catalog
        .entries()
        .iter()
        .flat_map(|entry| {
            entry
                .models
                .iter()
                .map(|model| format!("{}/{}", entry.provider.as_str(), model.model))
        })
        .collect::<Vec<_>>();
    if models["models"].as_array().is_none_or(Vec::is_empty) {
        for route in builtin_routes {
            println!("○ {route}");
        }
    }
    Ok(())
}

fn read_line(prompt: &str) -> Result<String, String> {
    use std::io::Write as _;
    print!("{prompt}");
    std::io::stdout()
        .flush()
        .map_err(|error| error.to_string())?;
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    Ok(line.trim().to_string())
}

pub(super) fn stdin_is_interactive() -> bool {
    use std::io::IsTerminal as _;
    std::io::stdin().is_terminal()
}

pub(super) async fn cmd_providers(mut args: Vec<String>) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "search" => {
            args.remove(0);
            return cmd_provider_search(args).await;
        }
        "connect" => {
            args.remove(0);
            return cmd_provider_connect(args).await;
        }
        "local" | "probe" => {
            args.remove(0);
            return cmd_provider_local(args).await;
        }
        "add" => {
            args.remove(0);
            return cmd_provider_add(args).await;
        }
        "delete" | "remove" | "disconnect" => {
            args.remove(0);
            let id = args
                .first()
                .ok_or("providers delete requires <provider_id>")?;
            let api = ensure_daemon().await?;
            let res = api.delete(&format!("/api/v1/providers/{id}")).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
            );
            return Ok(());
        }
        "reload" => {
            let api = ensure_daemon().await?;
            let res = api.post("/api/v1/providers/reload", json!({})).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
            );
            return Ok(());
        }
        "keys" => {
            let provider_id = args.get(1).ok_or("providers keys requires <provider_id>")?;
            let api = ensure_daemon().await?;
            let res = api.get("/api/v1/providers/manage").await?;
            let found = res["providers"]
                .as_array()
                .and_then(|arr| {
                    arr.iter()
                        .find(|p| p["id"].as_str() == Some(provider_id.as_str()))
                })
                .ok_or_else(|| format!("unknown provider `{provider_id}`"))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&found["keys"]).map_err(|e| e.to_string())?
            );
            return Ok(());
        }
        "test" => {
            args.remove(0);
            let provider_id = args
                .first()
                .ok_or("providers test requires <provider_id> [key_id]")?;
            let api = ensure_daemon().await?;
            let res = if let Some(key_id) = args.get(1) {
                api.post(
                    &format!("/api/v1/providers/{provider_id}/keys/{key_id}/test"),
                    json!({}),
                )
                .await?
            } else {
                api.post(&format!("/api/v1/providers/{provider_id}/test"), json!({}))
                    .await?
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
            );
            return Ok(());
        }
        "list" => {}
        other => return Err(format!("unknown providers command `{other}`")),
    }
    let api = ensure_daemon().await?;
    let providers = api.get("/api/v1/providers/manage").await?;
    for provider in providers["providers"].as_array().into_iter().flatten() {
        let keys = provider["keys"].as_array().map_or(0, Vec::len);
        println!(
            "{} {:<16} {:<8} {:<12} {:<8} {}",
            if provider["ready"].as_bool().unwrap_or(false) {
                "●"
            } else {
                "○"
            },
            provider["id"].as_str().unwrap_or(""),
            provider["source"].as_str().unwrap_or(""),
            provider["wire"].as_str().unwrap_or(""),
            if keys > 0 {
                format!("{keys} key(s)")
            } else {
                String::new()
            },
            provider["base_url"].as_str().unwrap_or("")
        );
    }
    Ok(())
}

async fn cmd_provider_search(args: Vec<String>) -> Result<(), String> {
    let json_out = args.iter().any(|arg| arg == "--json");
    let query = args
        .iter()
        .find(|arg| !arg.starts_with("--"))
        .cloned()
        .unwrap_or_default();
    let api = ensure_daemon().await?;
    let path = if query.is_empty() {
        "/api/v1/providers/catalog".to_string()
    } else {
        format!("/api/v1/providers/catalog?q={}", urlencode(&query))
    };
    let res = api.get(&path).await?;
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let providers = res["providers"].as_array().cloned().unwrap_or_default();
    let total = providers.len();
    println!("provider catalog · {total} provider(s) · popular and local first");
    for provider in providers.iter().take(40) {
        let supported = provider["supported"].as_bool().unwrap_or(false);
        println!(
            "{} {:<22} {:<8} {:<18} {}",
            if supported { "✓" } else { "!" },
            provider["id"].as_str().unwrap_or(""),
            provider["tier"].as_str().unwrap_or(""),
            provider["wire"].as_str().unwrap_or(""),
            if supported {
                provider["name"].as_str().unwrap_or("")
            } else {
                provider["unsupported_reason"]
                    .as_str()
                    .unwrap_or("unsupported")
            }
        );
    }
    println!("connect: `fcode providers connect <id>` (paste key when prompted)");
    Ok(())
}

async fn cmd_provider_local(args: Vec<String>) -> Result<(), String> {
    let json_out = args.iter().any(|arg| arg == "--json");
    let api = ensure_daemon().await?;
    let res = api.post("/api/v1/providers/local/probe", json!({})).await?;
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let servers = res["servers"].as_array().cloned().unwrap_or_default();
    if servers.is_empty() {
        println!("no local OpenAI-compatible server detected on loopback");
        return Ok(());
    }
    for server in servers {
        let models = server["models"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .take(5)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        println!(
            "● {:<10} {}  models: {}",
            server["id"].as_str().unwrap_or(""),
            server["base_url"].as_str().unwrap_or(""),
            if models.is_empty() { "auto" } else { &models }
        );
    }
    Ok(())
}

pub(super) async fn cmd_provider_connect(args: Vec<String>) -> Result<(), String> {
    connect_provider_with_api(args, None, false).await
}

pub(super) async fn cmd_provider_setup() -> Result<(), String> {
    connect_provider_with_api(Vec::new(), None, true).await
}

async fn connect_provider_with_api(
    mut args: Vec<String>,
    api: Option<Api>,
    fail_on_test_failure: bool,
) -> Result<(), String> {
    let json_out = args.iter().any(|arg| arg == "--json");
    let mut id = None;
    let mut key = None;
    let mut key_env = None;
    let mut base_url = None;
    let mut wire = None;
    let mut models: Option<Vec<String>> = None;
    let mut test = true;
    let mut iter = args.drain(..);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--key" | "--api-key" => key = Some(iter.next().ok_or("--key requires a value")?),
            "--key-env" | "--api-key-env" => {
                key_env = Some(iter.next().ok_or("--key-env requires a value")?)
            }
            "--base-url" => base_url = Some(iter.next().ok_or("--base-url requires a value")?),
            "--wire" => wire = Some(iter.next().ok_or("--wire requires a value")?),
            "--models" => {
                models = Some(
                    iter.next()
                        .ok_or("--models requires a comma-separated list")?
                        .split(',')
                        .map(str::trim)
                        .filter(|model| !model.is_empty())
                        .map(str::to_string)
                        .collect(),
                )
            }
            "--no-test" => test = false,
            "--test" => test = true,
            "--json" => {}
            other if other.starts_with("--") => {
                return Err(format!("unknown providers connect option `{other}`"));
            }
            other => id = Some(other.to_string()),
        }
    }
    let api = match api {
        Some(api) => api,
        None => ensure_daemon().await?,
    };
    let catalog = api.get("/api/v1/providers/catalog").await?;
    let local = api.post("/api/v1/providers/local/probe", json!({})).await?;
    let mut id = match id {
        Some(id) => id,
        None => {
            if !stdin_is_interactive() {
                return Err("providers connect requires <id> in non-interactive mode".into());
            }
            println!("Step 1/2 · Pick a provider");
            let local_servers = local["servers"].as_array().cloned().unwrap_or_default();
            if !local_servers.is_empty() {
                println!("Detected local servers:");
                for (index, server) in local_servers.iter().enumerate() {
                    println!(
                        "  [L{}] {}  {}",
                        index + 1,
                        server["id"].as_str().unwrap_or(""),
                        server["base_url"].as_str().unwrap_or("")
                    );
                }
            }
            println!("Popular / supported catalog:");
            for (index, provider) in catalog["providers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|provider| provider["supported"].as_bool().unwrap_or(false))
                .take(12)
                .enumerate()
            {
                println!(
                    "  [{:>2}] {:<20} {}",
                    index + 1,
                    provider["id"].as_str().unwrap_or(""),
                    provider["name"].as_str().unwrap_or("")
                );
            }
            let answer = read_line("Provider id or list number: ")?;
            if let Some(rest) = answer
                .strip_prefix('L')
                .or_else(|| answer.strip_prefix('l'))
            {
                if let Ok(index) = rest.parse::<usize>()
                    && let Some(server) = local_servers.get(index.saturating_sub(1))
                {
                    server["id"].as_str().unwrap_or("ollama").to_string()
                } else {
                    return Err("invalid local selection".into());
                }
            } else if let Ok(index) = answer.parse::<usize>() {
                catalog["providers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|provider| provider["supported"].as_bool().unwrap_or(false))
                    .nth(index.saturating_sub(1))
                    .and_then(|provider| provider["id"].as_str())
                    .map(str::to_string)
                    .ok_or("invalid provider selection")?
            } else {
                answer
            }
        }
    };
    id = id.trim().to_ascii_lowercase();
    let entry = catalog["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|provider| provider["id"].as_str() == Some(id.as_str()));
    if let Some(entry) = entry
        && !entry["supported"].as_bool().unwrap_or(false)
    {
        return Err(format!(
            "provider `{id}` is unsupported: {}",
            entry["unsupported_reason"]
                .as_str()
                .unwrap_or("wire dialect unavailable")
        ));
    }
    let is_local = entry.is_some_and(|entry| entry["local"].as_bool().unwrap_or(false));
    let is_vertex = entry.is_some_and(|entry| entry["wire"].as_str() == Some("vertex"))
        || id == "google-vertex";
    let needs_key = !is_local && !is_vertex;
    if needs_key && key.is_none() && key_env.is_none() && stdin_is_interactive() {
        println!("Step 2/2 · Paste API key for {id} (leave empty to use env var)");
        let secret = read_line("API key: ")?;
        if !secret.is_empty() {
            key = Some(secret);
        }
    }
    if needs_key && key.is_none() && key_env.is_none() && !stdin_is_interactive() {
        return Err(
            "provider requires --key <KEY> or --key-env <ENV> in non-interactive mode".into(),
        );
    }
    let mut body = json!({
        "id": id,
        "test": test,
    });
    if let Some(key) = key {
        body["api_key"] = json!(key);
    }
    if let Some(env) = key_env {
        body["api_key_env"] = json!(env);
    }
    if let Some(base_url) = base_url {
        body["base_url"] = json!(base_url);
    }
    if let Some(wire) = wire {
        body["wire"] = json!(wire);
    }
    if let Some(models) = models {
        body["chat_models"] = json!(models);
    }
    let res = api.post("/api/v1/providers/connect", body).await?;
    let ok = res["test"]["ok"].as_bool().unwrap_or(false);
    let skipped = res["test"]["skipped"].as_bool().unwrap_or(false);
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{} {} connected · test {}",
            if ok { "✓" } else { "!" },
            id,
            if skipped {
                "skipped".to_string()
            } else if ok {
                format!(
                    "passed ({} model(s), {} ms)",
                    res["test"]["models_count"].as_u64().unwrap_or(0),
                    res["test"]["latency_ms"].as_u64().unwrap_or(0)
                )
            } else {
                format!(
                    "failed: {}",
                    res["test"]["error"].as_str().unwrap_or("unknown error")
                )
            }
        );
    }
    if fail_on_test_failure && !skipped && !ok {
        return Err(format!(
            "provider `{id}` connection test failed: {}",
            res["test"]["error"].as_str().unwrap_or("unknown error")
        ));
    }
    Ok(())
}

pub(super) async fn cmd_provider_add(args: Vec<String>) -> Result<(), String> {
    let mut id = None;
    let mut base_url = None;
    let mut api_key_env = String::new();
    let mut api_key = None;
    let mut wire = "openai_chat".to_string();
    let mut models = Vec::new();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--id" => id = Some(iter.next().ok_or("--id requires a value")?),
            "--base-url" => base_url = Some(iter.next().ok_or("--base-url requires a value")?),
            "--api-key-env" => api_key_env = iter.next().ok_or("--api-key-env requires a value")?,
            "--api-key" | "--key" => {
                api_key = Some(iter.next().ok_or("--api-key requires a value")?)
            }
            "--wire" => wire = iter.next().ok_or("--wire requires a value")?,
            "--models" => {
                models = iter
                    .next()
                    .ok_or("--models requires a comma-separated list")?
                    .split(',')
                    .map(str::trim)
                    .filter(|model| !model.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            other => return Err(format!("unknown providers add option `{other}`")),
        }
    }
    let id = id.ok_or("providers add requires --id")?;
    let base_url = base_url.ok_or("providers add requires --base-url")?;
    if id.is_empty()
        || id.len() > 48
        || !id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
        || id == "vultr"
    {
        return Err(
            "provider id must be lowercase [a-z0-9_-] and must not shadow a built-in".to_string(),
        );
    }
    if models.is_empty() {
        return Err("--models requires at least one model".to_string());
    }
    if !matches!(
        wire.as_str(),
        "openai_chat"
            | "openai_responses"
            | "anthropic_messages"
            | "gemini_native"
            | "vertex"
            | "ollama"
    ) {
        return Err(
            "--wire must be openai_chat, openai_responses, anthropic_messages, gemini_native, vertex, or ollama"
                .to_string(),
        );
    }
    let api = ensure_daemon().await?;
    let mut body = json!({
        "id": id,
        "base_url": base_url,
        "wire": wire,
        "chat_models": models,
    });
    if !api_key_env.is_empty() {
        body["api_key_env"] = json!(api_key_env);
    }
    if let Some(api_key) = api_key {
        body["keys"] = json!([{
            "id": "key-1",
            "name": "default",
            "api_key": api_key,
            "enabled": true,
            "priority": 1,
            "weight": 1
        }]);
    }
    let res = api.post("/api/v1/providers/manage", body).await?;
    println!(
        "saved provider `{id}` via daemon · ready={}",
        res["provider"]["ready"].as_bool().unwrap_or(false)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use axum::extract::State;
    use axum::routing::{get, post};
    use axum::{Json, Router};

    async fn handler(
        State(seen): State<Arc<Mutex<Vec<String>>>>,
        uri: axum::http::Uri,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        seen.lock()
            .expect("seen")
            .push(format!("{} {}", uri.path(), body));
        match uri.path() {
            "/api/v1/providers/connect" => Json(json!({
                "ok": true,
                "provider": {"id": "mock-local"},
                "test": {"ok": true, "skipped": false, "models_count": 1, "latency_ms": 4},
                "models": ["m1"]
            })),
            _ => Json(json!({"ok": true})),
        }
    }

    async fn failing_handler(
        State(seen): State<Arc<Mutex<Vec<String>>>>,
        uri: axum::http::Uri,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        seen.lock()
            .expect("seen")
            .push(format!("{} {}", uri.path(), body));
        match uri.path() {
            "/api/v1/providers/connect" => Json(json!({
                "ok": true,
                "provider": {"id": "mock-local"},
                "test": {
                    "ok": false,
                    "skipped": false,
                    "models_count": 0,
                    "latency_ms": 2,
                    "error": "connection refused"
                },
                "models": ["m1"]
            })),
            _ => Json(json!({"ok": true})),
        }
    }

    async fn health() -> Json<Value> {
        Json(json!({"status": "ok"}))
    }

    async fn failing_connect_router(
        seen: Arc<Mutex<Vec<String>>>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route("/healthz", get(health))
            .route(
                "/api/v1/providers/catalog",
                get(|| async {
                    Json(json!({"ok": true, "providers": [
                        {"id": "mock-local", "name": "Mock Local", "tier": "local", "wire": "openai_chat", "supported": true, "local": true, "models": ["m1"]}
                    ]}))
                }),
            )
            .route("/api/v1/providers/local/probe", post(failing_handler))
            .route("/api/v1/providers/connect", post(failing_handler))
            .with_state(seen);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let base = format!("http://{addr}");
        (base, server)
    }

    #[tokio::test]
    async fn cli_provider_connect_uses_shared_daemon_endpoint() {
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route("/healthz", get(health))
            .route(
                "/api/v1/providers/catalog",
                get(|| async {
                    Json(json!({"ok": true, "providers": [
                        {"id": "mock-local", "name": "Mock Local", "tier": "local", "wire": "openai_chat", "supported": true, "local": true, "models": ["m1"]}
                    ]}))
                }),
            )
            .route("/api/v1/providers/local/probe", post(handler))
            .route("/api/v1/providers/connect", post(handler))
            .with_state(Arc::clone(&seen));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(format!("http://{addr}")).expect("api");
        connect_provider_with_api(
            vec![
                "mock-local".to_string(),
                "--key".to_string(),
                "sk-test".to_string(),
                "--base-url".to_string(),
                "http://127.0.0.1:4321/v1".to_string(),
                "--json".to_string(),
            ],
            Some(api),
            false,
        )
        .await
        .expect("connect");
        server.abort();
        let seen = seen.lock().expect("seen").clone();
        assert!(
            seen.iter()
                .any(|entry| entry.starts_with("/api/v1/providers/local/probe "))
        );
        let connect_call = seen
            .iter()
            .find(|entry| entry.starts_with("/api/v1/providers/connect "))
            .expect("connect call");
        assert!(connect_call.contains("\"id\":\"mock-local\""));
        assert!(connect_call.contains("\"api_key\":\"sk-test\""));
        assert!(connect_call.contains("\"base_url\":\"http://127.0.0.1:4321/v1\""));
    }

    #[tokio::test]
    async fn acp_setup_fails_when_the_connection_test_fails() {
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let (base, server) = failing_connect_router(Arc::clone(&seen)).await;
        let api = Api::with_base(base.clone()).expect("api");
        let args = vec![
            "mock-local".to_string(),
            "--key".to_string(),
            "sk-test".to_string(),
            "--base-url".to_string(),
            "http://127.0.0.1:4321/v1".to_string(),
        ];
        let setup_error = connect_provider_with_api(args.clone(), Some(api), true)
            .await
            .expect_err("setup must fail when the connection test fails");
        assert!(
            setup_error.contains("connection test failed"),
            "unexpected error: {setup_error}"
        );
        assert!(
            setup_error.contains("connection refused"),
            "unexpected error: {setup_error}"
        );

        // `fcode providers connect` keeps its documented behavior and returns
        // success after saving even when the connection test fails.
        let api = Api::with_base(base).expect("api");
        connect_provider_with_api(args, Some(api), false)
            .await
            .expect("providers connect keeps saving on test failure");
        server.abort();
    }
}
