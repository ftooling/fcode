// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
#![warn(missing_docs)]

//! Native provider wire drivers and the strict model allowlist gate.
//!
//! `docs/PROVIDER_MATRIX.md` is the single source of truth. The built-in
//! providers reject every unlisted model with
//! [`ProviderError::ModelNotAllowed`] before an HTTP request is built. Custom
//! providers declared in `providers.toml` carry their own explicit lists.

pub mod auth;
pub mod capabilities;
pub mod catalog;
pub mod config;
pub mod config_store;
pub mod dialects;
pub mod driver;
pub mod error;
pub mod full_catalog;
pub mod governor;
pub mod key_pool;
pub mod policy;
pub mod presets;
pub mod router;
pub mod sse;
pub mod transport;
pub mod wire;
pub mod xingchi;

pub use auth::ApiKey;
pub use capabilities::{ModelCapabilityProfile, SwarmRole, all_profiles, profile_for};
pub use catalog::{CatalogEntry, HealthProbe, ModelHealth, ModelStatus, ProviderCatalog};
pub use config::ProviderConfig;
pub use config_store::{
    GlobalSettings, ProvidersDocument, StoredKeyEntry, StoredProviderConfig, WorkspaceOverride,
    WorkspacesDocument,
};
pub use dialects::{ANTHROPIC_VERSION, DialectDriver};
pub use driver::{ARCEHUB_BASE_URL, OpenAiChatDriver, VULTR_BASE_URL, arcehub, vultr};
pub use error::ProviderError;
pub use full_catalog::{
    FullCatalog, FullCatalogModel, FullCatalogProvider, catalog_provider, full_catalog,
    search_catalog,
};
pub use governor::{
    BreakerStatus, DEFAULT_FAILURE_THRESHOLD, DEFAULT_OPEN_FOR_SECS, Governor, GovernorError,
    Permit, RATE_WINDOW_SECS, RateLimitPolicy,
};
pub use key_pool::{
    KeyHealth, KeyPool, KeySource, KeySummary, PoolKeyEntry, RotationStrategy, SelectedKey,
};
pub use policy::{
    ARCEHUB_CHAT_MODELS, ARCEHUB_DENIED_MODELS, ModelCapability, ModelPolicy, ProviderId,
    VULTR_CHAT_MODELS, VULTR_IMAGE_MODELS, XINGCHI_CHAT_MODELS,
};
pub use presets::{PRESETS, ProviderPreset, WireKind, preset};
pub use router::{ModelRole, Route, fallback, route};
pub use sse::{SSE_CONTENT_TYPE, SSE_DONE, SseEvent, is_event_stream, merge_sse_chat, parse_sse};
pub use transport::{HttpRequest, HttpResponse, HttpTransport};
pub use wire::{
    ChatChoice, ChatMessage, ChatRequest, ChatResponse, ChatRole, FunctionCall, FunctionDefinition,
    MAX_REQUEST_BYTES, ToolCall, ToolDefinition, Usage,
};
pub use xingchi::{
    ResponsesContent, ResponsesInput, ResponsesRequest, ResponsesRole, ResponsesTool,
    XINGCHI_BASE_URL, XINGCHI_CLIENT_PROFILE, XingchiDriver, XingchiFunctionCall, XingchiResponse,
};

/// Allowlist revision mirrored from `docs/PROVIDER_MATRIX.md`.
pub const ALLOWLIST_REVISION: &str = "2026-12-14";

/// The crate name, retained for smoke checks.
pub const CRATE_NAME: &str = "fcode-provider";
