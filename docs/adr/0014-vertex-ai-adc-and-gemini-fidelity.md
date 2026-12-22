# ADR 0014: Native Google Vertex AI dialect, ADC/OAuth2 auth, and Gemini fidelity

Status: accepted (v1.0.5)

## Context

Issue #24 asked for native Vertex AI support and a full Gemini upgrade. The
`WireKind::Vertex` variant existed but `DialectDriver` rejected it, Gemini tool
results were sent as plain user text, `thoughtSignature` was dropped across
multi-turn function calls, and `cachedContentTokenCount` was not reported in
`Usage`.

## Decision

1. `WireKind::Vertex` is implemented natively in `crates/fcode-provider` with
   zero Python or LiteLLM runtime dependencies.
   - Endpoint builder supports global (`aiplatform.googleapis.com`) and regional
     (`{location}-aiplatform.googleapis.com`) URLs under
     `/v1/projects/{project}/locations/{location}/publishers/google/models/{model}:generateContent`.
   - Auth uses Google Cloud Application Default Credentials: service-account
     JWT exchange from `GOOGLE_APPLICATION_CREDENTIALS`, authorized-user refresh
     token exchange from `~/.config/gcloud/application_default_credentials.json`,
     and `gcloud auth application-default print-access-token` fallback.
   - Access tokens are cached in memory and refreshed before expiry.
2. `gemini_body()` and `gemini_response()` are shared by Gemini Native and
   Vertex AI:
   - `ChatRole::Tool` serializes native `functionResponse` parts (grouped in one
     user turn) with the tool name and JSON object response.
   - `thoughtSignature` round-trips on model text parts and functionCall parts
     through `ChatMessage`, `ToolCall`, `ModelToolCall`, and the
     `ToolCallRequested` journal event.
   - `cachedContentTokenCount` maps to `Usage.cached_prompt_tokens`, and
     `thoughtsTokenCount` maps to `Usage.reasoning_tokens`.
   - `TokenUsage` carries `cached_input_tokens` through step events and
     telemetry.
3. The catalog marks unsupported wires (Bedrock, Azure, Vertex Anthropic
   rawPredict) explicitly with `supported: false` and a reason, and filters
   Vertex AI models to Gemini-native models.

## Consequences

- `google-vertex` can be connected with ADC and no API key through the shared
  two-step connect flow.
- Offline tests use a mock transport for endpoint construction, token exchange,
  caching, functionResponse/thoughtSignature round-trips, and cached tokens.
- Live Vertex smoke tests remain opt-in and are documented in
  `docs/PROVIDERS.md`.
