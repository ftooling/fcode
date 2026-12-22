// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Out-of-the-box provider presets for user-supplied credentials.
//!
//! The built-in relay providers remain governed by the
//! strict live-verified allowlist in [`crate::policy`]. Presets in this module
//! are user-configured providers: they are never selected implicitly, they never
//! borrow a built-in credential, and their model list is an editable default
//! rather than a security boundary.

use serde::{Deserialize, Serialize};

/// Wire protocol spoken by a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireKind {
    /// OpenAI-compatible `POST /chat/completions`.
    OpenAiChat,
    /// OpenAI Responses API `POST /responses`.
    OpenAiResponses,
    /// Anthropic Messages `POST /messages`.
    AnthropicMessages,
    /// Google Gemini `POST /models/{model}:generateContent`.
    GeminiNative,
    /// AWS Bedrock (or a Bedrock-compatible gateway) endpoint.
    Bedrock,
    /// Google Vertex AI (or a Vertex-compatible gateway) endpoint.
    Vertex,
    /// Azure OpenAI resource endpoint with deployment names.
    Azure,
    /// Local Ollama server (OpenAI-compatible `/v1` surface).
    Ollama,
}

impl WireKind {
    /// Stable lowercase label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiChat => "openai_chat",
            Self::OpenAiResponses => "openai_responses",
            Self::AnthropicMessages => "anthropic_messages",
            Self::GeminiNative => "gemini_native",
            Self::Bedrock => "bedrock",
            Self::Vertex => "vertex",
            Self::Azure => "azure",
            Self::Ollama => "ollama",
        }
    }

    /// Parse a wire label.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "openai_chat" | "openai" => Some(Self::OpenAiChat),
            "openai_responses" | "responses" => Some(Self::OpenAiResponses),
            "anthropic_messages" | "anthropic" => Some(Self::AnthropicMessages),
            "gemini_native" | "gemini" => Some(Self::GeminiNative),
            "bedrock" => Some(Self::Bedrock),
            "vertex" => Some(Self::Vertex),
            "azure" => Some(Self::Azure),
            "ollama" => Some(Self::Ollama),
            _ => None,
        }
    }
}

/// One provider preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderPreset {
    /// Stable id used in routes and `providers.toml`.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Base URL; empty when the user must supply an endpoint (Azure, gateways).
    pub base_url: &'static str,
    /// Environment variable holding the key; empty for zero-key local servers.
    pub api_key_env: &'static str,
    /// Wire protocol.
    pub wire: WireKind,
    /// Whether the endpoint is expected to run on loopback.
    pub local: bool,
    /// Editable default chat models.
    pub models: &'static [&'static str],
    /// One-line description.
    pub description: &'static str,
}

const OPENAI_MODELS: &[&str] = &["gpt-5.2", "gpt-5.2-mini", "gpt-4.1", "o4-mini"];
const ANTHROPIC_MODELS: &[&str] = &["claude-sonnet-4-5", "claude-opus-4-1", "claude-haiku-4-5"];
const GEMINI_MODELS: &[&str] = &["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.0-flash"];
const OPENROUTER_MODELS: &[&str] = &[
    "anthropic/claude-sonnet-4.5",
    "openai/gpt-5.2",
    "google/gemini-2.5-pro",
    "deepseek/deepseek-chat",
];
const DEEPSEEK_MODELS: &[&str] = &["deepseek-chat", "deepseek-reasoner"];
const XAI_MODELS: &[&str] = &["grok-4", "grok-3", "grok-3-mini"];
const GROQ_MODELS: &[&str] = &[
    "openai/gpt-oss-120b",
    "llama-3.3-70b-versatile",
    "qwen/qwen3-32b",
];
const MISTRAL_MODELS: &[&str] = &[
    "mistral-large-latest",
    "codestral-latest",
    "mistral-small-latest",
];
const TOGETHER_MODELS: &[&str] = &[
    "meta-llama/Llama-3.3-70B-Instruct-Turbo",
    "Qwen/Qwen2.5-Coder-32B-Instruct",
];
const FIREWORKS_MODELS: &[&str] = &[
    "accounts/fireworks/models/llama-v3p3-70b-instruct",
    "accounts/fireworks/models/qwen3-coder-480b-a35b-instruct",
];
const CEREBRAS_MODELS: &[&str] = &["llama-3.3-70b", "qwen-3-32b"];
const PERPLEXITY_MODELS: &[&str] = &["sonar-pro", "sonar", "sonar-reasoning-pro"];
const GITHUB_MODELS: &[&str] = &[
    "openai/gpt-4.1",
    "openai/gpt-4o",
    "meta/Llama-3.3-70B-Instruct",
];
const GITHUB_COPILOT_MODELS: &[&str] = &["gpt-4.1", "gpt-4o", "claude-sonnet-4.5"];
const COHERE_MODELS: &[&str] = &["command-a-03-2025", "command-r-plus-08-2024"];
const HUGGINGFACE_MODELS: &[&str] = &[
    "Qwen/Qwen2.5-Coder-32B-Instruct",
    "meta-llama/Llama-3.3-70B-Instruct",
];
const CUSTOM_MODELS: &[&str] = &["your-model"];
const OLLAMA_MODELS: &[&str] = &["qwen2.5-coder:7b", "llama3.3:70b", "deepseek-r1:8b"];
const LMSTUDIO_MODELS: &[&str] = &["local-model"];
const LLAMACPP_MODELS: &[&str] = &["local-model"];
const VLLM_MODELS: &[&str] = &["local-model"];
const GOOGLE_VERTEX_MODELS: &[&str] = &[
    "gemini-4-neon",
    "gemini-4-hydrogen",
    "gemini-4-carbon",
    "gemini-3.5-flash",
    "gemini-3.1-pro-preview-customtools",
];

/// All presets, cloud first, then zero-key local servers.
pub const PRESETS: &[ProviderPreset] = &[
    ProviderPreset {
        id: "openai",
        name: "OpenAI",
        base_url: "https://api.openai.com/v1",
        api_key_env: "OPENAI_API_KEY",
        wire: WireKind::OpenAiResponses,
        local: false,
        models: OPENAI_MODELS,
        description: "OpenAI Responses API with native tools",
    },
    ProviderPreset {
        id: "anthropic",
        name: "Anthropic",
        base_url: "https://api.anthropic.com/v1",
        api_key_env: "ANTHROPIC_API_KEY",
        wire: WireKind::AnthropicMessages,
        local: false,
        models: ANTHROPIC_MODELS,
        description: "Anthropic Messages with prompt caching and extended thinking",
    },
    ProviderPreset {
        id: "gemini",
        name: "Google Gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta",
        api_key_env: "GEMINI_API_KEY",
        wire: WireKind::GeminiNative,
        local: false,
        models: GEMINI_MODELS,
        description: "Native Gemini generateContent API",
    },
    ProviderPreset {
        id: "google-vertex",
        name: "Google Vertex AI",
        base_url: "https://aiplatform.googleapis.com",
        api_key_env: "",
        wire: WireKind::Vertex,
        local: false,
        models: GOOGLE_VERTEX_MODELS,
        description: "Native Vertex AI Gemini with Google Cloud ADC (no API key)",
    },
    ProviderPreset {
        id: "openrouter",
        name: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        api_key_env: "OPENROUTER_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: OPENROUTER_MODELS,
        description: "One key for many model families",
    },
    ProviderPreset {
        id: "deepseek",
        name: "DeepSeek",
        base_url: "https://api.deepseek.com/v1",
        api_key_env: "DEEPSEEK_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: DEEPSEEK_MODELS,
        description: "DeepSeek chat and reasoning models",
    },
    ProviderPreset {
        id: "xai",
        name: "xAI",
        base_url: "https://api.x.ai/v1",
        api_key_env: "XAI_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: XAI_MODELS,
        description: "Grok models",
    },
    ProviderPreset {
        id: "groq",
        name: "Groq",
        base_url: "https://api.groq.com/openai/v1",
        api_key_env: "GROQ_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: GROQ_MODELS,
        description: "Low-latency open-model inference",
    },
    ProviderPreset {
        id: "mistral",
        name: "Mistral AI",
        base_url: "https://api.mistral.ai/v1",
        api_key_env: "MISTRAL_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: MISTRAL_MODELS,
        description: "Mistral and Codestral models",
    },
    ProviderPreset {
        id: "together",
        name: "Together AI",
        base_url: "https://api.together.xyz/v1",
        api_key_env: "TOGETHER_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: TOGETHER_MODELS,
        description: "Open-weight model hosting",
    },
    ProviderPreset {
        id: "fireworks",
        name: "Fireworks AI",
        base_url: "https://api.fireworks.ai/inference/v1",
        api_key_env: "FIREWORKS_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: FIREWORKS_MODELS,
        description: "Fast open-model inference",
    },
    ProviderPreset {
        id: "cerebras",
        name: "Cerebras",
        base_url: "https://api.cerebras.ai/v1",
        api_key_env: "CEREBRAS_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: CEREBRAS_MODELS,
        description: "Wafer-scale low-latency inference",
    },
    ProviderPreset {
        id: "perplexity",
        name: "Perplexity",
        base_url: "https://api.perplexity.ai",
        api_key_env: "PERPLEXITY_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: PERPLEXITY_MODELS,
        description: "Search-grounded Sonar models",
    },
    ProviderPreset {
        id: "github-models",
        name: "GitHub Models",
        base_url: "https://models.inference.ai.azure.com",
        api_key_env: "GITHUB_TOKEN",
        wire: WireKind::OpenAiChat,
        local: false,
        models: GITHUB_MODELS,
        description: "GitHub-hosted model inference",
    },
    ProviderPreset {
        id: "github-copilot",
        name: "GitHub Copilot",
        base_url: "https://api.githubcopilot.com",
        api_key_env: "GITHUB_TOKEN",
        wire: WireKind::OpenAiChat,
        local: false,
        models: GITHUB_COPILOT_MODELS,
        description: "Copilot subscription endpoint with OpenAI chat wire",
    },
    ProviderPreset {
        id: "cohere",
        name: "Cohere",
        base_url: "https://api.cohere.com/compatibility/v1",
        api_key_env: "COHERE_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: COHERE_MODELS,
        description: "Cohere compatibility API for Command models",
    },
    ProviderPreset {
        id: "huggingface",
        name: "Hugging Face",
        base_url: "https://router.huggingface.co/v1",
        api_key_env: "HF_TOKEN",
        wire: WireKind::OpenAiChat,
        local: false,
        models: HUGGINGFACE_MODELS,
        description: "Hugging Face Inference Providers router",
    },
    ProviderPreset {
        id: "azure-openai",
        name: "Azure OpenAI",
        base_url: "",
        api_key_env: "AZURE_OPENAI_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: &["gpt-4.1", "gpt-4o"],
        description: "Your Azure resource endpoint and deployment names",
    },
    ProviderPreset {
        id: "bedrock-gateway",
        name: "Bedrock-compatible gateway",
        base_url: "",
        api_key_env: "BEDROCK_GATEWAY_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: &["anthropic.claude-sonnet-4-5"],
        description: "A Bedrock-compatible OpenAI gateway you operate",
    },
    ProviderPreset {
        id: "vertex-gateway",
        name: "Vertex-compatible gateway",
        base_url: "",
        api_key_env: "VERTEX_GATEWAY_API_KEY",
        wire: WireKind::OpenAiChat,
        local: false,
        models: &["google/gemini-2.5-pro"],
        description: "A Vertex-compatible OpenAI gateway you operate",
    },
    ProviderPreset {
        id: "ollama",
        name: "Ollama",
        base_url: "http://127.0.0.1:11434/v1",
        api_key_env: "",
        wire: WireKind::OpenAiChat,
        local: true,
        models: OLLAMA_MODELS,
        description: "Zero-key local models with automatic discovery",
    },
    ProviderPreset {
        id: "lmstudio",
        name: "LM Studio",
        base_url: "http://127.0.0.1:1234/v1",
        api_key_env: "",
        wire: WireKind::OpenAiChat,
        local: true,
        models: LMSTUDIO_MODELS,
        description: "Zero-key local OpenAI-compatible server",
    },
    ProviderPreset {
        id: "llamacpp",
        name: "llama.cpp",
        base_url: "http://127.0.0.1:8080/v1",
        api_key_env: "",
        wire: WireKind::OpenAiChat,
        local: true,
        models: LLAMACPP_MODELS,
        description: "Zero-key llama.cpp server",
    },
    ProviderPreset {
        id: "vllm",
        name: "vLLM",
        base_url: "http://127.0.0.1:8000/v1",
        api_key_env: "",
        wire: WireKind::OpenAiChat,
        local: true,
        models: VLLM_MODELS,
        description: "Zero-key vLLM server",
    },
    ProviderPreset {
        id: "custom",
        name: "Custom",
        base_url: "",
        api_key_env: "",
        wire: WireKind::OpenAiChat,
        local: false,
        models: CUSTOM_MODELS,
        description: "Any OpenAI-compatible endpoint you supply",
    },
];

/// Look up a preset by id.
#[must_use]
pub fn preset(id: &str) -> Option<&'static ProviderPreset> {
    PRESETS.iter().find(|preset| preset.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_ids_are_unique_and_wire_kinds_round_trip() {
        let mut ids = PRESETS.iter().map(|preset| preset.id).collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PRESETS.len());
        for wire in [
            WireKind::OpenAiChat,
            WireKind::OpenAiResponses,
            WireKind::AnthropicMessages,
            WireKind::GeminiNative,
            WireKind::Bedrock,
            WireKind::Vertex,
            WireKind::Azure,
            WireKind::Ollama,
        ] {
            assert_eq!(WireKind::parse(wire.as_str()), Some(wire));
        }
        for label in ["bedrock", "vertex", "azure", "ollama"] {
            assert!(WireKind::parse(label).is_some(), "`{label}` must parse");
        }
        assert!(WireKind::parse("xmlrpc").is_none());
    }

    #[test]
    fn presets_cover_cloud_local_and_gateways() {
        assert!(PRESETS.iter().filter(|preset| preset.local).count() >= 4);
        assert!(PRESETS.iter().filter(|preset| !preset.local).count() >= 12);
        assert!(PRESETS.iter().any(|preset| preset.base_url.is_empty()));
        for preset in PRESETS {
            assert!(!preset.id.is_empty());
            assert!(!preset.models.is_empty());
            if !preset.local && !preset.base_url.is_empty() {
                assert!(preset.base_url.starts_with("https://"), "{}", preset.id);
            }
        }
        for id in [
            "openai",
            "anthropic",
            "gemini",
            "google-vertex",
            "openrouter",
            "deepseek",
            "xai",
            "groq",
            "mistral",
            "together",
            "fireworks",
            "cerebras",
            "perplexity",
            "github-models",
            "github-copilot",
            "azure-openai",
            "bedrock-gateway",
            "vertex-gateway",
            "cohere",
            "huggingface",
            "ollama",
            "lmstudio",
            "llamacpp",
            "vllm",
            "custom",
        ] {
            assert!(preset(id).is_some(), "missing preset `{id}`");
        }
        let copilot = preset("github-copilot").expect("copilot");
        assert_eq!(copilot.base_url, "https://api.githubcopilot.com");
        assert_eq!(copilot.api_key_env, "GITHUB_TOKEN");
        assert_eq!(copilot.wire, WireKind::OpenAiChat);
        let cohere = preset("cohere").expect("cohere");
        assert_eq!(cohere.base_url, "https://api.cohere.com/compatibility/v1");
        assert_eq!(cohere.api_key_env, "COHERE_API_KEY");
        let huggingface = preset("huggingface").expect("huggingface");
        assert_eq!(huggingface.base_url, "https://router.huggingface.co/v1");
        assert_eq!(huggingface.api_key_env, "HF_TOKEN");
    }

    #[test]
    fn deprecated_1017_model_appears_in_no_preset() {
        for preset in PRESETS {
            for model in preset.models {
                assert!(
                    !model.contains("1017"),
                    "preset `{}` still lists `{model}`",
                    preset.id
                );
            }
        }
    }
}
