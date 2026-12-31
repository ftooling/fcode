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
pub mod backoff;
pub mod capabilities;
pub mod catalog;
pub mod config;
pub mod config_store;
pub mod connect;
pub mod dialects;
pub mod driver;
pub mod error;
pub mod full_catalog;
pub mod governor;
pub mod key_pool;
pub mod local_probe;
pub mod policy;
pub mod presets;
pub mod router;
pub mod sse;
pub mod transport;
pub mod vertex;
pub mod wire;

pub use auth::ApiKey;
pub use backoff::{
    BackoffPolicy, MAX_RETRY_AFTER_MS, MAX_RETRY_AFTER_SECS, RetryNotice, RetryObserver,
};
pub use capabilities::{ModelCapabilityProfile, SwarmRole, all_profiles, profile_for};
pub use catalog::{CatalogEntry, HealthProbe, ModelHealth, ModelStatus, ProviderCatalog};
pub use config::ProviderConfig;
pub use config_store::{
    GlobalSettings, ProvidersDocument, StoredKeyEntry, StoredProviderConfig, WorkspaceOverride,
    WorkspacesDocument,
};
pub use dialects::{ANTHROPIC_VERSION, DialectDriver};
pub use driver::{OpenAiChatDriver, VULTR_BASE_URL, vultr};
pub use error::ProviderError;
pub use full_catalog::{
    FullCatalog, FullCatalogModel, FullCatalogProvider, active_catalog_override_path,
    catalog_provider, clear_runtime_catalog, clear_runtime_catalog_at, embedded_catalog,
    full_catalog, model_output_limit, parse_and_validate_catalog, save_runtime_catalog_raw,
    save_runtime_catalog_raw_to, search_catalog,
};
pub use governor::{
    BreakerStatus, DEFAULT_FAILURE_THRESHOLD, DEFAULT_OPEN_FOR_SECS, Governor, GovernorError,
    Permit, RATE_WINDOW_SECS, RateLimitPolicy,
};
pub use key_pool::{
    KeyHealth, KeyPool, KeySource, KeySummary, PoolKeyEntry, RotationStrategy, SelectedKey,
};
pub use local_probe::{LOCAL_PROBE_TIMEOUT, parse_openai_models_json, probe_local_preset};
pub use policy::{ModelCapability, ModelPolicy, ProviderId, VULTR_CHAT_MODELS, VULTR_IMAGE_MODELS};
pub use presets::{PRESETS, ProviderPreset, WireKind, preset};
/// Shared `ring` cryptography crate for sibling workspace crates.
///
/// Re-exported so signature verification in the daemon uses the exact locked
/// `ring` version without adding another dependency edge to `Cargo.lock`.
pub use ring;
pub use router::{ModelRole, Route, fallback, route};
pub use sse::{
    SSE_CONTENT_TYPE, SSE_DONE, SseDeltaEmitter, SseEvent, SseStreamDecoder, is_event_stream,
    merge_sse_chat, parse_sse,
};
pub use transport::{HttpRequest, HttpResponse, HttpTransport};
pub use vertex::{AdcCredential, VertexAuth, vertex_url};

pub use connect::{
    ConnectMethod, DeviceAuthorization, DevicePoll, OAuthConfig, OAuthToken,
    exchange_authorization_code, poll_device_token, redact_secret, safe_connect_status,
    start_device_authorization, supported_methods,
};
pub use wire::{
    ChatChoice, ChatMessage, ChatRequest, ChatResponse, ChatRole, FunctionCall, FunctionDefinition,
    MAX_REQUEST_BYTES, ToolCall, ToolDefinition, Usage,
};

/// Allowlist revision mirrored from `docs/PROVIDER_MATRIX.md`.
pub const ALLOWLIST_REVISION: &str = "2026-12-14";

/// The crate name, retained for smoke checks.
pub const CRATE_NAME: &str = "fcode-provider";
