// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fcode_provider::{FullCatalog, FullCatalogModel, FullCatalogProvider, preset};
use url::{Host, Url};

const CATALOG_SYNC_URL: &str = "https://models.dev/api.json";
const CATALOG_SYNC_TIMEOUT_SECS: u64 = 60;
const MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;
const FORBIDDEN_CATALOG_TOKENS: [&str; 3] = ["1017", "arcehub", "xingchi"];
const GATEWAY_PROVIDER_IDS: [&str; 4] =
    ["cloudflare-ai-gateway", "helicone", "huggingface", "vercel"];

struct CatalogProviderSpec {
    id: &'static str,
    name: &'static str,
    tier: &'static str,
    auth_modes: &'static [&'static str],
    wire: &'static str,
    base_url: &'static str,
    api_key_env: &'static str,
    doc: &'static str,
    local: bool,
    models: &'static [CatalogModelSpec],
}

struct CatalogModelSpec {
    id: &'static str,
    name: &'static str,
    context: u64,
    output: u64,
    tool_call: bool,
    reasoning: bool,
}

const OLLAMA_MODELS: &[CatalogModelSpec] = &[
    CatalogModelSpec {
        id: "qwen2.5-coder:7b",
        name: "Qwen 2.5 Coder 7B",
        context: 32768,
        output: 8192,
        tool_call: true,
        reasoning: false,
    },
    CatalogModelSpec {
        id: "llama3.3:70b",
        name: "Llama 3.3 70B",
        context: 131072,
        output: 8192,
        tool_call: true,
        reasoning: false,
    },
    CatalogModelSpec {
        id: "deepseek-r1:8b",
        name: "DeepSeek R1 8B",
        context: 65536,
        output: 8192,
        tool_call: true,
        reasoning: true,
    },
];

const LMSTUDIO_MODELS: &[CatalogModelSpec] = &[CatalogModelSpec {
    id: "local-model",
    name: "Local Loaded Model",
    context: 32768,
    output: 8192,
    tool_call: true,
    reasoning: false,
}];

const LLAMACPP_MODELS: &[CatalogModelSpec] = &[CatalogModelSpec {
    id: "local-model",
    name: "Local GGUF Model",
    context: 32768,
    output: 8192,
    tool_call: true,
    reasoning: false,
}];

const VLLM_MODELS: &[CatalogModelSpec] = &[CatalogModelSpec {
    id: "local-model",
    name: "Local vLLM Model",
    context: 32768,
    output: 8192,
    tool_call: true,
    reasoning: false,
}];

const CUSTOM_MODELS: &[CatalogModelSpec] = &[CatalogModelSpec {
    id: "your-model",
    name: "Custom Model",
    context: 128000,
    output: 8192,
    tool_call: true,
    reasoning: false,
}];

const POPULAR_PROVIDER_SPECS: &[CatalogProviderSpec] = &[
    CatalogProviderSpec {
        id: "openai",
        name: "OpenAI",
        tier: "popular",
        auth_modes: &["api_key", "oauth_device"],
        wire: "openai_responses",
        base_url: "https://api.openai.com/v1",
        api_key_env: "OPENAI_API_KEY",
        doc: "https://platform.openai.com/docs/models",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "anthropic",
        name: "Anthropic",
        tier: "popular",
        auth_modes: &["api_key", "oauth_device"],
        wire: "anthropic_messages",
        base_url: "https://api.anthropic.com/v1",
        api_key_env: "ANTHROPIC_API_KEY",
        doc: "https://docs.anthropic.com/en/docs/about-claude/models",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "gemini",
        name: "Google Gemini",
        tier: "popular",
        auth_modes: &["api_key"],
        wire: "gemini_native",
        base_url: "https://generativelanguage.googleapis.com/v1beta",
        api_key_env: "GOOGLE_API_KEY",
        doc: "https://ai.google.dev/gemini-api/docs/models",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "openrouter",
        name: "OpenRouter",
        tier: "popular",
        auth_modes: &["api_key"],
        wire: "openai_chat",
        base_url: "https://openrouter.ai/api/v1",
        api_key_env: "OPENROUTER_API_KEY",
        doc: "https://openrouter.ai/models",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "xai",
        name: "xAI",
        tier: "popular",
        auth_modes: &["api_key"],
        wire: "openai_chat",
        base_url: "https://api.x.ai/v1",
        api_key_env: "XAI_API_KEY",
        doc: "https://docs.x.ai/docs/models",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "deepseek",
        name: "DeepSeek",
        tier: "popular",
        auth_modes: &["api_key"],
        wire: "openai_chat",
        base_url: "https://api.deepseek.com",
        api_key_env: "DEEPSEEK_API_KEY",
        doc: "https://api-docs.deepseek.com/quick_start/pricing",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "mistral",
        name: "Mistral",
        tier: "popular",
        auth_modes: &["api_key"],
        wire: "openai_chat",
        base_url: "https://api.mistral.ai/v1",
        api_key_env: "MISTRAL_API_KEY",
        doc: "https://docs.mistral.ai/getting-started/models/",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "groq",
        name: "Groq",
        tier: "popular",
        auth_modes: &["api_key"],
        wire: "openai_chat",
        base_url: "https://api.groq.com/openai/v1",
        api_key_env: "GROQ_API_KEY",
        doc: "https://console.groq.com/docs/models",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "fireworks",
        name: "Fireworks AI",
        tier: "popular",
        auth_modes: &["api_key"],
        wire: "openai_chat",
        base_url: "https://api.fireworks.ai/inference/v1",
        api_key_env: "FIREWORKS_API_KEY",
        doc: "https://fireworks.ai/docs/",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "together",
        name: "Together AI",
        tier: "popular",
        auth_modes: &["api_key"],
        wire: "openai_chat",
        base_url: "https://api.together.xyz/v1",
        api_key_env: "TOGETHER_API_KEY",
        doc: "https://docs.together.ai/docs/serverless-models",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "github-copilot",
        name: "GitHub Copilot",
        tier: "popular",
        auth_modes: &["api_key", "oauth_device"],
        wire: "openai_chat",
        base_url: "https://api.githubcopilot.com",
        api_key_env: "COPILOT_GITHUB_TOKEN",
        doc: "https://docs.github.com/en/copilot",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "amazon-bedrock",
        name: "Amazon Bedrock",
        tier: "popular",
        auth_modes: &["cloud_iam", "api_key"],
        wire: "bedrock",
        base_url: "",
        api_key_env: "AWS_ACCESS_KEY_ID",
        doc: "https://docs.aws.amazon.com/bedrock/latest/userguide/models-supported.html",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "google-vertex",
        name: "Google Vertex AI",
        tier: "popular",
        auth_modes: &["cloud_iam", "api_key"],
        wire: "vertex",
        base_url: "",
        api_key_env: "GOOGLE_VERTEX_PROJECT",
        doc: "https://cloud.google.com/vertex-ai/generative-ai/docs/models",
        local: false,
        models: &[],
    },
    CatalogProviderSpec {
        id: "azure-openai",
        name: "Azure OpenAI",
        tier: "popular",
        auth_modes: &["cloud_iam", "api_key"],
        wire: "azure",
        base_url: "",
        api_key_env: "AZURE_RESOURCE_NAME",
        doc: "https://learn.microsoft.com/en-us/azure/ai-services/openai/concepts/models",
        local: false,
        models: &[],
    },
];

const LOCAL_PROVIDER_SPECS: &[CatalogProviderSpec] = &[
    CatalogProviderSpec {
        id: "ollama",
        name: "Ollama",
        tier: "local",
        auth_modes: &["local_auto", "api_key"],
        wire: "ollama",
        base_url: "http://127.0.0.1:11434/v1",
        api_key_env: "",
        doc: "https://ollama.com/",
        local: true,
        models: OLLAMA_MODELS,
    },
    CatalogProviderSpec {
        id: "lmstudio",
        name: "LM Studio",
        tier: "local",
        auth_modes: &["local_auto"],
        wire: "openai_chat",
        base_url: "http://127.0.0.1:1234/v1",
        api_key_env: "",
        doc: "https://lmstudio.ai/",
        local: true,
        models: LMSTUDIO_MODELS,
    },
    CatalogProviderSpec {
        id: "llamacpp",
        name: "llama.cpp",
        tier: "local",
        auth_modes: &["local_auto"],
        wire: "openai_chat",
        base_url: "http://127.0.0.1:8080/v1",
        api_key_env: "",
        doc: "https://github.com/ggml-org/llama.cpp",
        local: true,
        models: LLAMACPP_MODELS,
    },
    CatalogProviderSpec {
        id: "vllm",
        name: "vLLM",
        tier: "local",
        auth_modes: &["local_auto", "api_key"],
        wire: "openai_chat",
        base_url: "http://127.0.0.1:8000/v1",
        api_key_env: "",
        doc: "https://docs.vllm.ai/",
        local: true,
        models: VLLM_MODELS,
    },
];

const CUSTOM_PROVIDER_SPEC: CatalogProviderSpec = CatalogProviderSpec {
    id: "custom",
    name: "Custom Endpoint",
    tier: "custom",
    auth_modes: &["api_key", "local_auto"],
    wire: "openai_chat",
    base_url: "",
    api_key_env: "",
    doc: "",
    local: false,
    models: CUSTOM_MODELS,
};

fn catalog_contains_forbidden(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    FORBIDDEN_CATALOG_TOKENS
        .iter()
        .any(|token| lower.contains(token))
}

fn catalog_has_forbidden_fields(catalog: &FullCatalog) -> bool {
    catalog.providers.iter().any(|provider| {
        [
            &provider.id,
            &provider.name,
            &provider.wire,
            &provider.base_url,
            &provider.api_key_env,
            &provider.doc,
        ]
        .iter()
        .any(|value| catalog_contains_forbidden(value))
            || provider
                .auth_modes
                .iter()
                .any(|mode| catalog_contains_forbidden(mode))
            || provider.models.iter().any(|model| {
                catalog_contains_forbidden(&model.id) || catalog_contains_forbidden(&model.name)
            })
    })
}

fn provider_spec(id: &str) -> Option<&'static CatalogProviderSpec> {
    POPULAR_PROVIDER_SPECS
        .iter()
        .chain(LOCAL_PROVIDER_SPECS.iter())
        .find(|spec| spec.id == id)
}

fn builtin_catalog_provider(spec: &CatalogProviderSpec) -> FullCatalogProvider {
    FullCatalogProvider {
        id: spec.id.to_string(),
        name: spec.name.to_string(),
        tier: spec.tier.to_string(),
        auth_modes: spec
            .auth_modes
            .iter()
            .map(|mode| (*mode).to_string())
            .collect(),
        wire: spec.wire.to_string(),
        base_url: spec.base_url.to_string(),
        api_key_env: spec.api_key_env.to_string(),
        doc: spec.doc.to_string(),
        local: spec.local,
        models: spec
            .models
            .iter()
            .map(|model| FullCatalogModel {
                id: model.id.to_string(),
                name: model.name.to_string(),
                context: model.context,
                output: model.output,
                tool_call: model.tool_call,
                reasoning: model.reasoning,
            })
            .collect(),
    }
}

fn catalog_provider_order(
    left: &FullCatalogProvider,
    right: &FullCatalogProvider,
) -> std::cmp::Ordering {
    fn rank(tier: &str) -> u8 {
        match tier {
            "popular" => 0,
            "local" => 1,
            "cloud" | "gateway" => 2,
            "custom" => 3,
            _ => 2,
        }
    }
    let left_rank = rank(&left.tier);
    let right_rank = rank(&right.tier);
    left_rank
        .cmp(&right_rank)
        .then_with(|| {
            if left_rank == 0 {
                let left_index = POPULAR_PROVIDER_SPECS
                    .iter()
                    .position(|spec| spec.id == left.id)
                    .unwrap_or(usize::MAX);
                let right_index = POPULAR_PROVIDER_SPECS
                    .iter()
                    .position(|spec| spec.id == right.id)
                    .unwrap_or(usize::MAX);
                left_index.cmp(&right_index)
            } else if left_rank == 1 {
                let left_index = LOCAL_PROVIDER_SPECS
                    .iter()
                    .position(|spec| spec.id == left.id)
                    .unwrap_or(usize::MAX);
                let right_index = LOCAL_PROVIDER_SPECS
                    .iter()
                    .position(|spec| spec.id == right.id)
                    .unwrap_or(usize::MAX);
                left_index.cmp(&right_index)
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .then_with(|| left.id.cmp(&right.id))
}

fn sanitize_catalog(catalog: FullCatalog) -> FullCatalog {
    let mut providers = Vec::new();
    for mut provider in catalog.providers {
        let forbidden = [
            &provider.id,
            &provider.name,
            &provider.base_url,
            &provider.api_key_env,
            &provider.doc,
        ]
        .iter()
        .any(|value| catalog_contains_forbidden(value));
        if forbidden {
            continue;
        }
        provider.models.retain(|model| {
            !catalog_contains_forbidden(&model.id) && !catalog_contains_forbidden(&model.name)
        });
        if provider.models.is_empty() {
            continue;
        }
        providers.push(provider);
    }
    providers.sort_by(catalog_provider_order);
    let provider_count = providers.len();
    FullCatalog {
        version: catalog.version,
        provider_count,
        providers,
    }
}

fn json_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn json_u64(value: Option<&Value>) -> u64 {
    value
        .and_then(|entry| {
            entry.as_u64().or_else(|| {
                entry
                    .as_f64()
                    .filter(|number| number.is_finite() && *number > 0.0)
                    .map(|number| number.trunc() as u64)
            })
        })
        .unwrap_or(0)
}

fn derive_api_key_env(id: &str) -> String {
    let mut normalized = String::new();
    for ch in id.chars() {
        if ch.is_ascii_alphanumeric() {
            normalized.push(ch.to_ascii_uppercase());
        } else if !normalized.is_empty() && !normalized.ends_with('_') {
            normalized.push('_');
        }
    }
    let trimmed = normalized.trim_matches('_');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}_API_KEY")
    }
}

fn infer_catalog_wire(id: &str, provider: &Value) -> String {
    if let Some(wire) = json_str(provider, "wire") {
        return wire.to_string();
    }
    let npm = provider
        .get("npm")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    match id {
        "google-vertex" => return "vertex".to_string(),
        "amazon-bedrock" => return "bedrock".to_string(),
        "azure-openai" | "azure-cognitive-services" => return "azure".to_string(),
        "ollama" => return "ollama".to_string(),
        _ => {}
    }
    if id.contains("anthropic") || npm.contains("anthropic") {
        "anthropic_messages".to_string()
    } else if npm.contains("google") || npm.contains("gemini") {
        "gemini_native".to_string()
    } else if npm == "@ai-sdk/openai" {
        "openai_responses".to_string()
    } else {
        "openai_chat".to_string()
    }
}

fn normalize_raw_model(id: &str, value: &Value) -> Option<FullCatalogModel> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    let name = json_str(value, "name").unwrap_or(id);
    if catalog_contains_forbidden(id) || catalog_contains_forbidden(name) {
        return None;
    }
    let limit = value.get("limit");
    let context = json_u64(
        limit
            .and_then(|limit| limit.get("context"))
            .or_else(|| value.get("context")),
    );
    let output = json_u64(
        limit
            .and_then(|limit| limit.get("output"))
            .or_else(|| value.get("output")),
    );
    let tool_call = value
        .get("tool_call")
        .and_then(Value::as_bool)
        .or_else(|| {
            value
                .get("tool")
                .and_then(|tool| tool.get("call"))
                .and_then(Value::as_bool)
        })
        .unwrap_or(false);
    let reasoning = value
        .get("reasoning")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(FullCatalogModel {
        id: id.to_string(),
        name: name.to_string(),
        context,
        output,
        tool_call,
        reasoning,
    })
}

fn collect_raw_models(provider: &Value) -> Vec<FullCatalogModel> {
    let Some(models) = provider.get("models") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match models {
        Value::Array(items) => {
            for item in items {
                if !item.is_object() {
                    continue;
                }
                let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                if let Some(model) = normalize_raw_model(id, item) {
                    out.push(model);
                }
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if !item.is_object() {
                    continue;
                }
                let id = item.get("id").and_then(Value::as_str).unwrap_or(key);
                if let Some(model) = normalize_raw_model(id, item) {
                    out.push(model);
                }
            }
        }
        _ => {}
    }
    out
}

fn normalize_raw_provider(id: &str, value: &Value) -> Option<FullCatalogProvider> {
    let spec = provider_spec(id);
    let name = spec
        .map(|spec| spec.name.to_string())
        .unwrap_or_else(|| json_str(value, "name").unwrap_or(id).to_string());
    let tier = spec.map(|spec| spec.tier.to_string()).unwrap_or_else(|| {
        if GATEWAY_PROVIDER_IDS.contains(&id) {
            "gateway".to_string()
        } else {
            "cloud".to_string()
        }
    });
    let auth_modes = spec
        .map(|spec| {
            spec.auth_modes
                .iter()
                .map(|mode| (*mode).to_string())
                .collect()
        })
        .unwrap_or_else(|| {
            value
                .get("auth_modes")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .filter(|items| !items.is_empty())
                .unwrap_or_else(|| vec!["api_key".to_string()])
        });
    let wire = spec
        .map(|spec| spec.wire.to_string())
        .unwrap_or_else(|| infer_catalog_wire(id, value));
    let base_url = spec
        .map(|spec| spec.base_url.to_string())
        .unwrap_or_else(|| {
            json_str(value, "api")
                .or_else(|| json_str(value, "base_url"))
                .or_else(|| {
                    preset(id)
                        .map(|preset| preset.base_url)
                        .filter(|url| !url.is_empty())
                })
                .unwrap_or("")
                .to_string()
        });
    let api_key_env = spec
        .map(|spec| spec.api_key_env.to_string())
        .unwrap_or_else(|| {
            if let Some(env) = json_str(value, "api_key_env") {
                return env.to_string();
            }
            if let Some(first) = value
                .get("env")
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|env| !env.is_empty())
            {
                return first.to_string();
            }
            derive_api_key_env(id)
        });
    let doc = spec
        .map(|spec| spec.doc.to_string())
        .unwrap_or_else(|| json_str(value, "doc").unwrap_or("").to_string());
    let local = spec.map(|spec| spec.local).unwrap_or(false);
    let models = collect_raw_models(value);
    if models.is_empty() {
        return None;
    }
    let provider = FullCatalogProvider {
        id: id.to_string(),
        name,
        tier,
        auth_modes,
        wire,
        base_url,
        api_key_env,
        doc,
        local,
        models,
    };
    let forbidden = [
        &provider.id,
        &provider.name,
        &provider.base_url,
        &provider.api_key_env,
        &provider.doc,
    ]
    .iter()
    .any(|value| catalog_contains_forbidden(value));
    if forbidden { None } else { Some(provider) }
}

fn normalize_raw_catalog(root: &Value) -> Result<FullCatalog, String> {
    let Some(object) = root.as_object() else {
        return Err("models.dev catalog must be a JSON object".to_string());
    };
    let has_gemini = object.contains_key("gemini");
    let has_azure_openai = object.contains_key("azure-openai");
    let has_fireworks = object.contains_key("fireworks");
    let has_together = object.contains_key("together");
    let mut providers: BTreeMap<String, FullCatalogProvider> = BTreeMap::new();
    for (key, value) in object {
        if !value.is_object() {
            continue;
        }
        let declared = value
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or(key.as_str());
        let id = match declared {
            "google" => {
                if has_gemini {
                    continue;
                }
                "gemini"
            }
            "azure" => {
                if has_azure_openai {
                    continue;
                }
                "azure-openai"
            }
            "fireworks-ai" => {
                if has_fireworks {
                    continue;
                }
                "fireworks"
            }
            "togetherai" => {
                if has_together {
                    continue;
                }
                "together"
            }
            other => other,
        };
        if let Some(provider) = normalize_raw_provider(id, value) {
            providers.entry(provider.id.clone()).or_insert(provider);
        }
    }
    if providers.is_empty() {
        return Err("models.dev catalog contains no accepted providers".to_string());
    }
    for spec in LOCAL_PROVIDER_SPECS {
        let provider = builtin_catalog_provider(spec);
        providers.insert(provider.id.clone(), provider);
    }
    let custom = builtin_catalog_provider(&CUSTOM_PROVIDER_SPEC);
    providers.insert(custom.id.clone(), custom);
    let mut list: Vec<FullCatalogProvider> = providers.into_values().collect();
    list.sort_by(catalog_provider_order);
    let provider_count = list.len();
    Ok(FullCatalog {
        version: 1,
        provider_count,
        providers: list,
    })
}

fn normalize_catalog_json(raw: &str) -> Result<(String, usize, usize), String> {
    let value: Value =
        serde_json::from_str(raw).map_err(|error| format!("invalid catalog JSON: {error}"))?;
    let is_full_catalog = value.get("providers").is_some_and(Value::is_array);
    let catalog = if is_full_catalog {
        let parsed: FullCatalog = serde_json::from_value(value)
            .map_err(|error| format!("invalid catalog JSON: {error}"))?;
        sanitize_catalog(parsed)
    } else {
        normalize_raw_catalog(&value)?
    };
    if catalog_has_forbidden_fields(&catalog) {
        return Err(
            "catalog contains a forbidden private relay or deprecated snapshot".to_string(),
        );
    }
    let serialized =
        serde_json::to_string(&catalog).map_err(|error| format!("serialize catalog: {error}"))?;
    let model_count = catalog
        .providers
        .iter()
        .map(|provider| provider.models.len())
        .sum();
    Ok((serialized, catalog.provider_count, model_count))
}

fn validate_sync_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|error| format!("invalid --url: {error}"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("--url must not embed credentials".to_string());
    }
    match url.scheme() {
        "https" => {
            if url.host_str().is_none() {
                return Err("--url requires a host".to_string());
            }
        }
        "http" => {
            let host = url.host().ok_or("--url requires a host")?;
            let loopback = match host {
                Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
                Host::Ipv4(ip) => ip.is_loopback(),
                Host::Ipv6(ip) => ip.is_loopback(),
            };
            if !loopback {
                return Err(
                    "--url must use https://; http:// is only allowed for loopback hosts (127.0.0.1, localhost, ::1)"
                        .to_string(),
                );
            }
        }
        other => {
            return Err(format!(
                "unsupported --url scheme `{other}`; use https:// or loopback http://"
            ));
        }
    }
    Ok(url)
}

struct SyncRequest {
    url: Url,
    reset: bool,
    json: bool,
}

fn parse_sync_request(args: &[String]) -> Result<SyncRequest, String> {
    let mut url = CATALOG_SYNC_URL.to_string();
    let mut reset = false;
    let mut json_out = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--url" => {
                url = iter.next().cloned().ok_or("--url requires a URL")?;
            }
            "--reset" => reset = true,
            "--json" => json_out = true,
            other if other.starts_with("--url=") => {
                url = other["--url=".len()..].to_string();
            }
            other => return Err(format!("unknown providers sync option `{other}`")),
        }
    }
    Ok(SyncRequest {
        url: validate_sync_url(&url)?,
        reset,
        json: json_out,
    })
}

#[derive(Debug)]
struct SyncOutcome {
    json: bool,
    reset: bool,
    removed: bool,
    cache_path: PathBuf,
    provider_count: usize,
    model_count: usize,
}

async fn read_bounded_catalog_body(mut response: reqwest::Response) -> Result<String, String> {
    if let Some(length) = response.content_length()
        && length > MAX_CATALOG_BYTES as u64
    {
        return Err(format!(
            "catalog response is {length} bytes, exceeding the {MAX_CATALOG_BYTES} byte limit"
        ));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("read catalog response: {error}"))?
    {
        if body.len().saturating_add(chunk.len()) > MAX_CATALOG_BYTES {
            return Err(format!(
                "catalog response exceeds the {MAX_CATALOG_BYTES} byte limit"
            ));
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|error| format!("read catalog response: {error}"))
}

async fn run_provider_sync_at(
    args: &[String],
    catalog_path: Option<&Path>,
) -> Result<SyncOutcome, String> {
    let request = parse_sync_request(args)?;
    let cache_path = catalog_path
        .map(Path::to_path_buf)
        .unwrap_or_else(fcode_provider::active_catalog_override_path);
    if request.reset {
        let removed = match catalog_path {
            Some(path) => fcode_provider::clear_runtime_catalog_at(path)?,
            None => fcode_provider::clear_runtime_catalog()?,
        };
        return Ok(SyncOutcome {
            json: request.json,
            reset: true,
            removed,
            cache_path,
            provider_count: 0,
            model_count: 0,
        });
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(CATALOG_SYNC_TIMEOUT_SECS))
        .build()
        .map_err(|error| format!("build HTTP client: {error}"))?;
    let response = client
        .get(request.url)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|error| format!("fetch catalog failed: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "catalog request failed with HTTP {}",
            status.as_u16()
        ));
    }
    let body = read_bounded_catalog_body(response).await?;
    let (serialized, provider_count, model_count) = normalize_catalog_json(&body)?;
    let saved = match catalog_path {
        Some(path) => fcode_provider::save_runtime_catalog_raw_to(path, &serialized)?,
        None => fcode_provider::save_runtime_catalog_raw(&serialized)?,
    };
    Ok(SyncOutcome {
        json: request.json,
        reset: false,
        removed: false,
        cache_path: saved,
        provider_count,
        model_count,
    })
}

async fn cmd_provider_sync(args: Vec<String>) -> Result<(), String> {
    let outcome = run_provider_sync_at(&args, None).await?;
    let daemon_running = match Api::new() {
        Ok(api) => api.health().await,
        Err(_) => false,
    };
    if outcome.json {
        let payload = if outcome.reset {
            json!({
                "ok": true,
                "action": "reset",
                "removed": outcome.removed,
                "cache_path": outcome.cache_path.display().to_string(),
                "daemon_running": daemon_running,
            })
        } else {
            json!({
                "ok": true,
                "action": "synced",
                "provider_count": outcome.provider_count,
                "model_count": outcome.model_count,
                "cache_path": outcome.cache_path.display().to_string(),
                "daemon_running": daemon_running,
            })
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).map_err(|error| error.to_string())?
        );
        return Ok(());
    }
    if outcome.reset {
        if outcome.removed {
            println!(
                "removed runtime catalog cache {}",
                outcome.cache_path.display()
            );
        } else {
            println!(
                "no runtime catalog cache at {}",
                outcome.cache_path.display()
            );
        }
    } else {
        println!(
            "synced {} providers ({} models) to {}",
            outcome.provider_count,
            outcome.model_count,
            outcome.cache_path.display()
        );
    }
    if daemon_running {
        println!(
            "restart the running daemon to load the updated catalog; new fcode runs pick it up automatically"
        );
    }
    Ok(())
}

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
        "sync" => {
            args.remove(0);
            return cmd_provider_sync(args).await;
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
            let res = api
                .delete(&format!("/api/v1/providers/{}", path_segment(id)?))
                .await?;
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
                    &format!(
                        "/api/v1/providers/{}/keys/{}/test",
                        path_segment(provider_id)?,
                        path_segment(key_id)?
                    ),
                    json!({}),
                )
                .await?
            } else {
                api.post(
                    &format!("/api/v1/providers/{}/test", path_segment(provider_id)?),
                    json!({}),
                )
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

    fn spawn_mock_catalog_server(
        status: &str,
        body: &str,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind mock");
        let addr = listener.local_addr().expect("mock addr");
        let status = status.to_string();
        let body = body.to_string();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let mut buffer = [0_u8; 4096];
                let _ = std::io::Read::read(&mut stream, &mut buffer);
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = std::io::Write::write_all(&mut stream, response.as_bytes());
                let _ = std::io::Write::flush(&mut stream);
            }
        });
        (format!("http://{addr}/api.json"), handle)
    }

    fn spawn_mock_catalog_declared_length_server(
        declared_length: usize,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind mock");
        let addr = listener.local_addr().expect("mock addr");
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let mut buffer = [0_u8; 4096];
                let _ = std::io::Read::read(&mut stream, &mut buffer);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {declared_length}\r\nConnection: close\r\n\r\n"
                );
                let _ = std::io::Write::write_all(&mut stream, response.as_bytes());
                let _ = std::io::Write::flush(&mut stream);
            }
        });
        (format!("http://{addr}/api.json"), handle)
    }

    fn spawn_mock_catalog_chunked_server(
        total_bytes: usize,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind mock");
        let addr = listener.local_addr().expect("mock addr");
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let mut buffer = [0_u8; 4096];
                let _ = std::io::Read::read(&mut stream, &mut buffer);
                let headers = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                if std::io::Write::write_all(&mut stream, headers.as_bytes()).is_err() {
                    continue;
                }
                let chunk = vec![b'x'; 64 * 1024];
                let mut sent = 0usize;
                let mut failed = false;
                while sent < total_bytes {
                    let len = (total_bytes - sent).min(chunk.len());
                    let size_line = format!("{len:x}\r\n");
                    if std::io::Write::write_all(&mut stream, size_line.as_bytes()).is_err()
                        || std::io::Write::write_all(&mut stream, &chunk[..len]).is_err()
                        || std::io::Write::write_all(&mut stream, b"\r\n").is_err()
                    {
                        failed = true;
                        break;
                    }
                    let _ = std::io::Write::flush(&mut stream);
                    sent += len;
                }
                if !failed {
                    let _ = std::io::Write::write_all(&mut stream, b"0\r\n\r\n");
                }
            }
        });
        (format!("http://{addr}/api.json"), handle)
    }

    #[test]
    fn raw_catalog_normalizer_maps_upstream_provider_aliases() {
        let alias_only = json!({
            "fireworks-ai": {
                "id": "fireworks-ai",
                "name": "Fireworks upstream",
                "api": "https://alias-fireworks.example/v1",
                "models": {
                    "fw-model": {
                        "id": "fw-model",
                        "name": "FW Model",
                        "limit": {"context": 1024, "output": 128}
                    }
                }
            },
            "togetherai": {
                "id": "togetherai",
                "name": "Together upstream",
                "api": "",
                "models": {
                    "tg-model": {
                        "id": "tg-model",
                        "name": "TG Model",
                        "limit": {"context": 2048, "output": 256}
                    }
                }
            }
        });
        let catalog = normalize_raw_catalog(&alias_only).expect("alias catalog");
        assert!(
            catalog
                .providers
                .iter()
                .all(|provider| provider.id != "fireworks-ai" && provider.id != "togetherai")
        );
        let fireworks = catalog
            .providers
            .iter()
            .find(|provider| provider.id == "fireworks")
            .expect("fireworks mapped from alias");
        assert_eq!(fireworks.tier, "popular");
        assert_eq!(fireworks.base_url, "https://api.fireworks.ai/inference/v1");
        assert_eq!(fireworks.models[0].id, "fw-model");
        let together = catalog
            .providers
            .iter()
            .find(|provider| provider.id == "together")
            .expect("together mapped from alias");
        assert_eq!(together.tier, "popular");
        assert_eq!(together.base_url, "https://api.together.xyz/v1");
        assert_eq!(together.models[0].id, "tg-model");

        let both_forms = json!({
            "fireworks": {
                "id": "fireworks",
                "models": {
                    "canonical-fw": {
                        "id": "canonical-fw",
                        "name": "Canonical FW",
                        "limit": {"context": 1024, "output": 128}
                    }
                }
            },
            "fireworks-ai": {
                "id": "fireworks-ai",
                "models": {
                    "alias-fw": {
                        "id": "alias-fw",
                        "name": "Alias FW",
                        "limit": {"context": 1024, "output": 128}
                    }
                }
            },
            "together": {
                "id": "together",
                "models": {
                    "canonical-tg": {
                        "id": "canonical-tg",
                        "name": "Canonical TG",
                        "limit": {"context": 2048, "output": 256}
                    }
                }
            },
            "togetherai": {
                "id": "togetherai",
                "models": {
                    "alias-tg": {
                        "id": "alias-tg",
                        "name": "Alias TG",
                        "limit": {"context": 2048, "output": 256}
                    }
                }
            }
        });
        let catalog = normalize_raw_catalog(&both_forms).expect("canonical catalog");
        let fireworks = catalog
            .providers
            .iter()
            .find(|provider| provider.id == "fireworks")
            .expect("canonical fireworks");
        assert_eq!(fireworks.models.len(), 1);
        assert_eq!(fireworks.models[0].id, "canonical-fw");
        let together = catalog
            .providers
            .iter()
            .find(|provider| provider.id == "together")
            .expect("canonical together");
        assert_eq!(together.models.len(), 1);
        assert_eq!(together.models[0].id, "canonical-tg");
    }

    #[test]
    fn raw_catalog_normalizer_maps_openai_sdk_npm_to_responses_wire() {
        let raw = json!({
            "responses-sdk": {
                "id": "responses-sdk",
                "npm": "@ai-sdk/openai",
                "api": "https://responses.example/v1",
                "models": {"responses-model": {"id": "responses-model", "name": "Responses Model"}}
            },
            "chat-compatible": {
                "id": "chat-compatible",
                "npm": "@ai-sdk/openai-compatible",
                "api": "https://compatible.example/v1",
                "models": {"compatible-model": {"id": "compatible-model", "name": "Compatible Model"}}
            },
            "explicit-chat": {
                "id": "explicit-chat",
                "npm": "@ai-sdk/openai",
                "wire": "anthropic_messages",
                "api": "https://explicit.example/v1",
                "models": {"explicit-model": {"id": "explicit-model", "name": "Explicit Model"}}
            }
        });
        let catalog = normalize_raw_catalog(&raw).expect("wire catalog");
        let wire_for = |id: &str| {
            catalog
                .providers
                .iter()
                .find(|provider| provider.id == id)
                .unwrap_or_else(|| panic!("missing provider `{id}`"))
                .wire
                .as_str()
        };
        assert_eq!(wire_for("responses-sdk"), "openai_responses");
        assert_eq!(wire_for("chat-compatible"), "openai_chat");
        assert_eq!(wire_for("explicit-chat"), "anthropic_messages");
    }

    #[test]
    fn raw_catalog_normalizer_skips_non_object_model_records() {
        let raw = json!({
            "acme": {
                "id": "acme",
                "api": "https://acme.example/v1",
                "models": {
                    "valid": {
                        "id": "valid",
                        "name": "Valid Model",
                        "limit": {"context": 4096, "output": 512}
                    },
                    "broken": null
                }
            }
        });
        let catalog = normalize_raw_catalog(&raw).expect("mixed model catalog");
        let acme = catalog
            .providers
            .iter()
            .find(|provider| provider.id == "acme")
            .expect("acme provider");
        assert_eq!(acme.models.len(), 1);
        assert_eq!(acme.models[0].id, "valid");
        assert_eq!(acme.models[0].context, 4096);
    }

    #[test]
    fn raw_catalog_normalizer_preserves_preset_endpoints_when_upstream_omits_api() {
        let raw = json!({
            "cerebras": {
                "id": "cerebras",
                "name": "Cerebras",
                "npm": "@ai-sdk/cerebras",
                "models": {"llama": {"id": "llama", "name": "Llama"}}
            },
            "cohere": {
                "id": "cohere",
                "name": "Cohere",
                "npm": "@ai-sdk/cohere",
                "models": {"command": {"id": "command", "name": "Command"}}
            },
            "perplexity": {
                "id": "perplexity",
                "name": "Perplexity",
                "api": "https://upstream.perplexity.example/v1",
                "models": {"sonar": {"id": "sonar", "name": "Sonar"}}
            }
        });
        let catalog = normalize_raw_catalog(&raw).expect("endpoint catalog");
        let base_url_for = |id: &str| {
            catalog
                .providers
                .iter()
                .find(|provider| provider.id == id)
                .unwrap_or_else(|| panic!("missing provider `{id}`"))
                .base_url
                .as_str()
        };
        assert_eq!(base_url_for("cerebras"), "https://api.cerebras.ai/v1");
        assert_eq!(
            base_url_for("cohere"),
            "https://api.cohere.com/compatibility/v1"
        );
        assert_eq!(
            base_url_for("perplexity"),
            "https://upstream.perplexity.example/v1"
        );
    }

    #[test]
    fn raw_catalog_normalizer_rejects_payloads_without_accepted_providers() {
        for payload in [json!({}), json!({"error": "upstream unavailable"})] {
            let error = normalize_raw_catalog(&payload).expect_err("must reject payload");
            assert!(
                error.contains("no accepted providers"),
                "unexpected error: {error}"
            );
        }
    }

    #[test]
    fn providers_sync_rejects_remote_http_and_allows_https_or_loopback() {
        assert!(validate_sync_url("https://models.dev/api.json").is_ok());
        assert!(validate_sync_url("http://127.0.0.1:8080/api.json").is_ok());
        assert!(validate_sync_url("http://localhost:8080/api.json").is_ok());
        assert!(validate_sync_url("http://[::1]:8080/api.json").is_ok());
        let error = validate_sync_url("http://example.com/api.json").expect_err("remote http");
        assert!(error.contains("loopback"), "unexpected error: {error}");
        assert!(validate_sync_url("ftp://models.dev/api.json").is_err());
    }

    #[tokio::test]
    async fn cli_providers_sync_fetches_models_dev_and_scrubs_private_entries() {
        let fixture = json!({
            "openai": {
                "id": "openai",
                "name": "OpenAI",
                "api": "https://api.openai.com/v1",
                "doc": "https://platform.openai.com/docs/models",
                "env": ["OPENAI_API_KEY"],
                "models": {
                    "gpt-test": {
                        "id": "gpt-test",
                        "name": "GPT Test",
                        "limit": {"context": 128000, "output": 8192},
                        "tool_call": true,
                        "reasoning": true
                    },
                    "deprecated": {
                        "id": concat!("model-", "1017"),
                        "name": "Deprecated Snapshot"
                    }
                }
            },
            "acme": {
                "id": "acme",
                "name": "Acme AI",
                "api": "https://api.acme.example/v1",
                "doc": "https://acme.example/docs",
                "env": ["ACME_API_KEY"],
                "models": {
                    "acme-1": {
                        "id": "acme-1",
                        "name": "Acme 1",
                        "limit": {"context": 8192, "output": 1024},
                        "tool_call": true,
                        "reasoning": false
                    }
                }
            },
            "arcehub": {
                "id": "arcehub",
                "name": "Private Relay",
                "api": "https://relay.example/v1",
                "models": {"hidden": {"id": "hidden"}}
            },
            "xingchi": {
                "id": "xingchi",
                "name": "Private Relay Two",
                "api": "https://relay2.example/v1",
                "models": {"hidden": {"id": "hidden"}}
            }
        });
        let body = serde_json::to_string(&fixture).expect("fixture json");
        let (url, handle) = spawn_mock_catalog_server("200 OK", &body);
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("catalog_data.json");
        let args = vec!["--url".to_string(), url, "--json".to_string()];
        let outcome = run_provider_sync_at(&args, Some(&path))
            .await
            .expect("sync");
        handle.join().expect("server thread");

        assert!(outcome.json);
        assert!(!outcome.reset);
        assert_eq!(outcome.cache_path, path);
        assert_eq!(outcome.provider_count, 7);
        assert_eq!(outcome.model_count, 9);

        let raw = std::fs::read_to_string(&path).expect("read cache");
        let lowered = raw.to_ascii_lowercase();
        for token in [
            concat!("arce", "hub"),
            concat!("xing", "chi"),
            concat!("10", "17"),
        ] {
            assert!(!lowered.contains(token), "forbidden token leaked: {token}");
        }
        let parsed = fcode_provider::parse_and_validate_catalog(&raw).expect("valid catalog");
        assert_eq!(parsed.provider_count, parsed.providers.len());

        let openai = parsed
            .providers
            .iter()
            .find(|provider| provider.id == "openai")
            .expect("openai provider");
        assert_eq!(openai.wire, "openai_responses");
        assert_eq!(openai.models.len(), 1);
        assert_eq!(openai.models[0].id, "gpt-test");
        assert!(openai.models[0].tool_call);
        assert!(openai.models[0].reasoning);

        let acme = parsed
            .providers
            .iter()
            .find(|provider| provider.id == "acme")
            .expect("acme provider");
        assert_eq!(acme.wire, "openai_chat");
        assert_eq!(acme.api_key_env, "ACME_API_KEY");
        assert_eq!(acme.tier, "cloud");

        for id in ["ollama", "lmstudio", "llamacpp", "vllm"] {
            assert!(
                parsed
                    .providers
                    .iter()
                    .any(|provider| provider.id == id && provider.tier == "local"),
                "local preset `{id}` must be preserved"
            );
        }
    }

    #[tokio::test]
    async fn cli_providers_sync_accepts_full_catalog_schema_and_scrubs_entries() {
        let catalog = json!({
            "version": 1,
            "provider_count": 2,
            "providers": [
                {
                    "id": "openai",
                    "name": "OpenAI",
                    "tier": "popular",
                    "auth_modes": ["api_key"],
                    "wire": "openai_responses",
                    "base_url": "https://api.openai.com/v1",
                    "api_key_env": "OPENAI_API_KEY",
                    "doc": "https://platform.openai.com/docs/models",
                    "local": false,
                    "models": [{
                        "id": "gpt-test",
                        "name": "GPT Test",
                        "context": 128000,
                        "output": 8192,
                        "tool_call": true,
                        "reasoning": false
                    }]
                },
                {
                    "id": "arcehub",
                    "name": "Private Relay",
                    "tier": "cloud",
                    "auth_modes": ["api_key"],
                    "wire": "openai_chat",
                    "base_url": "https://relay.example/v1",
                    "api_key_env": "RELAY_KEY",
                    "doc": "",
                    "local": false,
                    "models": [{
                        "id": "hidden",
                        "name": "Hidden",
                        "context": 1000,
                        "output": 100,
                        "tool_call": true,
                        "reasoning": false
                    }]
                }
            ]
        });
        let body = serde_json::to_string(&catalog).expect("catalog json");
        let (url, handle) = spawn_mock_catalog_server("200 OK", &body);
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("catalog_data.json");
        let args = vec!["--url".to_string(), url];
        let outcome = run_provider_sync_at(&args, Some(&path))
            .await
            .expect("sync full catalog");
        handle.join().expect("server thread");
        assert_eq!(outcome.provider_count, 1);
        let raw = std::fs::read_to_string(&path).expect("read cache");
        assert!(!raw.to_ascii_lowercase().contains(concat!("arce", "hub")));
        let parsed = fcode_provider::parse_and_validate_catalog(&raw).expect("valid catalog");
        assert_eq!(parsed.providers[0].id, "openai");
    }

    #[tokio::test]
    async fn cli_providers_sync_rejects_invalid_json() {
        let (url, handle) = spawn_mock_catalog_server("200 OK", "{not-json");
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("catalog_data.json");
        let args = vec!["--url".to_string(), url];
        let error = run_provider_sync_at(&args, Some(&path))
            .await
            .expect_err("invalid json must fail");
        handle.join().expect("server thread");
        assert!(
            error.contains("invalid catalog JSON"),
            "unexpected error: {error}"
        );
        assert!(!path.exists(), "invalid payload must not create a cache");
    }

    #[tokio::test]
    async fn cli_providers_sync_rejects_oversized_catalog_and_preserves_cache() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("catalog_data.json");
        let args_for = |url: String| vec!["--url".to_string(), url];

        std::fs::write(&path, "existing catalog sentinel").expect("seed cache");
        let (url, handle) =
            spawn_mock_catalog_declared_length_server(MAX_CATALOG_BYTES.saturating_add(1));
        let error = run_provider_sync_at(&args_for(url), Some(&path))
            .await
            .expect_err("declared oversized catalog must be rejected");
        handle.join().expect("server thread");
        assert!(error.contains("byte limit"), "unexpected error: {error}");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read cache"),
            "existing catalog sentinel"
        );

        let (url, handle) = spawn_mock_catalog_chunked_server(MAX_CATALOG_BYTES.saturating_add(1));
        let error = run_provider_sync_at(&args_for(url), Some(&path))
            .await
            .expect_err("chunked oversized catalog must be rejected");
        handle.join().expect("server thread");
        assert!(error.contains("byte limit"), "unexpected error: {error}");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read cache"),
            "existing catalog sentinel"
        );
    }

    #[tokio::test]
    async fn cli_providers_sync_allows_numeric_tokens_and_still_filters_strings() {
        let body = r#"{
            "openai": {
                "id": "openai",
                "name": "OpenAI",
                "api": "https://api.openai.com/v1",
                "doc": "https://platform.openai.com/docs/models",
                "env": ["OPENAI_API_KEY"],
                "models": {
                    "gpt-test": {
                        "id": "gpt-test",
                        "name": "GPT Test",
                        "limit": {"context": 101750, "output": 10170}
                    },
                    "deprecated": {
                        "id": "bad-1017-model",
                        "name": "Deprecated Snapshot"
                    },
                    "escaped": {
                        "id": "\u0061rcehub",
                        "name": "Private Relay"
                    }
                }
            },
            "bad-1017-provider": {
                "id": "bad-1017-provider",
                "name": "Deprecated Provider",
                "api": "https://deprecated.example/v1",
                "models": {
                    "bad-1017-model": {"id": "bad-1017-model", "name": "Bad"}
                }
            }
        }"#;
        let (url, handle) = spawn_mock_catalog_server("200 OK", body);
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("catalog_data.json");
        let args = vec!["--url".to_string(), url];
        let outcome = run_provider_sync_at(&args, Some(&path))
            .await
            .expect("numeric limits must not fail sync");
        handle.join().expect("server thread");
        assert!(outcome.provider_count > 0);
        let raw = std::fs::read_to_string(&path).expect("read cache");
        assert!(raw.contains("\"context\":101750"));
        assert!(raw.contains("\"output\":10170"));
        assert!(!raw.contains("bad-1017-model"));
        assert!(!raw.contains("bad-1017-provider"));
        assert!(!raw.to_ascii_lowercase().contains("arcehub"));
        let parsed = fcode_provider::parse_and_validate_catalog(&raw).expect("valid catalog");
        let openai = parsed
            .providers
            .iter()
            .find(|provider| provider.id == "openai")
            .expect("openai provider");
        assert_eq!(openai.models.len(), 1);
        assert_eq!(openai.models[0].id, "gpt-test");
        assert_eq!(openai.models[0].context, 101_750);
        assert_eq!(openai.models[0].output, 10_170);

        let forbidden_full = json!({
            "version": 1,
            "provider_count": 1,
            "providers": [{
                "id": "openai",
                "name": "OpenAI",
                "tier": "popular",
                "auth_modes": ["api_key"],
                "wire": "bad-1017",
                "base_url": "https://api.openai.com/v1",
                "api_key_env": "OPENAI_API_KEY",
                "doc": "https://platform.openai.com/docs/models",
                "local": false,
                "models": [{
                    "id": "gpt-test",
                    "name": "GPT Test",
                    "context": 101750,
                    "output": 10170,
                    "tool_call": true,
                    "reasoning": false
                }]
            }]
        });
        let error = normalize_catalog_json(&forbidden_full.to_string())
            .expect_err("forbidden token in a provider string field must fail");
        assert!(error.contains("forbidden"), "unexpected error: {error}");
    }

    #[tokio::test]
    async fn cli_providers_sync_reset_clears_runtime_cache() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("catalog_data.json");
        let raw = serde_json::to_string(fcode_provider::full_catalog()).expect("embedded json");
        fcode_provider::save_runtime_catalog_raw_to(&path, &raw).expect("seed cache");

        let args = vec!["--reset".to_string(), "--json".to_string()];
        let outcome = run_provider_sync_at(&args, Some(&path))
            .await
            .expect("reset");
        assert!(outcome.reset);
        assert!(outcome.json);
        assert!(outcome.removed);
        assert_eq!(outcome.cache_path, path);
        assert!(!path.exists());

        let again = run_provider_sync_at(&args, Some(&path))
            .await
            .expect("reset empty");
        assert!(!again.removed);
    }
}
