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

pub(super) async fn cmd_providers(mut args: Vec<String>) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "add" => {
            args.remove(0);
            return cmd_provider_add(args);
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
            let provider_id = args
                .get(1)
                .ok_or("providers test requires <provider_id> <key_id>")?;
            let key_id = args
                .get(2)
                .ok_or("providers test requires <provider_id> <key_id>")?;
            let api = ensure_daemon().await?;
            let res = api
                .post(
                    &format!("/api/v1/providers/{provider_id}/keys/{key_id}/test"),
                    json!({}),
                )
                .await?;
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
    let providers = api.get("/api/v1/providers").await?;
    for provider in providers["builtin"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(providers["custom"].as_array().into_iter().flatten())
    {
        println!(
            "{} {}  {}  {}",
            if provider["ready"].as_bool().unwrap_or(false) {
                "●"
            } else {
                "○"
            },
            provider["id"].as_str().unwrap_or(""),
            if provider["builtin"].as_bool().unwrap_or(false) {
                "built-in"
            } else {
                "custom"
            },
            provider["wire"].as_str().unwrap_or("")
        );
    }
    Ok(())
}

pub(super) fn cmd_provider_add(args: Vec<String>) -> Result<(), String> {
    let mut id = None;
    let mut base_url = None;
    let mut api_key_env = String::new();
    let mut wire = "openai_chat".to_string();
    let mut models = Vec::new();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--id" => id = Some(iter.next().ok_or("--id requires a value")?),
            "--base-url" => base_url = Some(iter.next().ok_or("--base-url requires a value")?),
            "--api-key-env" => api_key_env = iter.next().ok_or("--api-key-env requires a value")?,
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
        || matches!(id.as_str(), "vultr" | "arcehub" | "xingchi")
    {
        return Err(
            "provider id must be lowercase [a-z0-9_-] and must not shadow a built-in".to_string(),
        );
    }
    let parsed = url::Url::parse(&base_url).map_err(|error| format!("base URL: {error}"))?;
    let host = parsed
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']']);
    let local = matches!(host, "127.0.0.1" | "localhost" | "::1");
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && local) {
        return Err("base URL must be https, or loopback http".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("base URL must not contain credentials".to_string());
    }
    if api_key_env.is_empty() && !local {
        return Err("--api-key-env is required for a remote provider".to_string());
    }
    if !api_key_env.is_empty()
        && !api_key_env
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err("--api-key-env must be an uppercase environment variable name".to_string());
    }
    if models.is_empty() {
        return Err("--models requires at least one model".to_string());
    }
    if !matches!(
        wire.as_str(),
        "openai_chat" | "openai_responses" | "anthropic_messages" | "gemini_native"
    ) {
        return Err(
            "--wire must be openai_chat, openai_responses, anthropic_messages, or gemini_native"
                .to_string(),
        );
    }
    let path = fcode_provider::config_store::providers_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut document = if path.exists() {
        std::fs::read_to_string(&path)
            .map_err(|error| error.to_string())?
            .parse::<toml::Value>()
            .map_err(|error| error.to_string())?
    } else {
        toml::Value::Table(toml::map::Map::new())
    };
    let providers = document
        .as_table_mut()
        .ok_or("providers.toml root must be a table")?
        .entry("providers")
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .ok_or("providers must be a table")?;
    let mut entry = toml::map::Map::new();
    entry.insert("base_url".to_string(), toml::Value::String(base_url));
    entry.insert("wire".to_string(), toml::Value::String(wire));
    if !api_key_env.is_empty() {
        entry.insert("api_key_env".to_string(), toml::Value::String(api_key_env));
    }
    entry.insert(
        "chat_models".to_string(),
        toml::Value::Array(models.into_iter().map(toml::Value::String).collect()),
    );
    entry.insert("image_models".to_string(), toml::Value::Array(Vec::new()));
    providers.insert(id.clone(), toml::Value::Table(entry));
    let text = toml::to_string_pretty(&document).map_err(|error| error.to_string())?;
    let temp = path.with_extension("toml.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp).map_err(|error| error.to_string())?;
    std::io::Write::write_all(&mut file, text.as_bytes()).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())?;
    println!("wrote provider `{id}` to {}", path.display());
    println!("restart the daemon to load it");
    Ok(())
}
