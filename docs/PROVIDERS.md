# fcode Providers

Status: v1.1.0. Code: `crates/fcode-provider`, `crates/fcode-daemon/src/provider_backend.rs`.

---

## 1. Two boundaries

fcode has two independent model boundaries:

1. **Built-in allowlist**: the static gate in `crates/fcode-provider/src/policy.rs`.
   It is checked at config load and again before every HTTP request.
2. **Custom providers**: user-declared `providers.toml` entries. Each entry
   carries its own explicit model list and can never widen a built-in list.

An unlisted built-in model produces `ProviderError::ModelNotAllowed` with no
network activity.

---

## 2. Provider catalog and capabilities

### Bundled catalog

fcode embeds a snapshot of the [models.dev](https://models.dev) catalog: 330
providers with base URLs, wire labels, key env vars, and per-model context,
output, tool-call, and reasoning data. The snapshot is discovery data only.
Connecting a provider still requires a preset, `fcode providers connect <id>`, or
an explicit `providers.toml` entry, and scrubbed relays or deprecated models must
never appear in the shipped catalog.

Every catalog entry is audited against the native dialects and carries
`supported` plus `unsupported_reason` fields in `GET /api/v1/providers/catalog`
and the CLI/TUI/Desktop catalog views. `openai_chat`, `openai_responses`,
`anthropic_messages`, `gemini_native`, and `vertex` are supported; Bedrock, Azure,
and Vertex Anthropic rawPredict entries are visibly marked unavailable instead of
failing silently. Vertex AI catalog models are filtered to Gemini-native models.

### Two-step provider setup (CLI = TUI = Desktop)

All surfaces share the same daemon APIs:

1. Pick a provider from verified local servers on top (Ollama, LM Studio,
   llama.cpp, vLLM probed over loopback with a strict OpenAI `/v1/models` JSON
   check) plus the popular and searchable full catalog.
2. Connect with an explicit method, then run `Connect & Test`.

Supported connect methods:

- `api_key` (default): `fcode providers connect <id> --key <KEY>` or TUI `/connect <id> --key <KEY>`. Also accepts `--key-env`, `--base-url`, `--wire`, and `--models`.
- `device_code`: API-driven device authorization flow (`POST /api/v1/providers/connect/start` with `method: "device_code"`, then poll `/connect/poll`). The TUI can start/poll this flow only when the start request includes explicit OAuth endpoints (`client_id`, `device_authorization_url`, `token_url`); bundled catalog entries do not embed OAuth endpoints, so use API key connect unless you supply OAuth config.
- `browser`: API-driven browser/code flow (`/connect/start` then `/connect/complete` with `flow_id` and `code`). The TUI accepts `/connect <id> --flow <flow_id> --code <CODE> [--code-verifier <VERIFIER>]` for completion and can start browser flow only when explicit OAuth endpoints (`client_id`, `authorization_url`, `token_url`) are supplied.

Unknown method values are rejected. `--flow` requires `--code`, and `--code` requires `--flow`.

Full manual controls (custom Base URL, wire dialect, multi-key pool, headers,
model IDs, default model, raw config) stay in the collapsible Advanced / Manual
Edit section. Local resolution state and saved credentials go through
`POST /api/v1/providers/connect`, `POST /api/v1/providers/connect/start`, `POST /api/v1/providers/connect/poll`, `POST /api/v1/providers/connect/complete`, `POST /api/v1/providers/local/probe`,
`GET /api/v1/providers/catalog`, and the existing manage/key/test/delete APIs.

### Presets

fcode ships 25 presets for user-supplied credentials, including native
`google-vertex` (ADC, no API key). They are never selected
implicitly and they never reuse a built-in relay credential. The daemon registers
a preset when its environment variable is present; zero-key loopback presets are
always registered.

| Family | Presets |
|---|---|
| Cloud | OpenAI, Anthropic, Google Gemini, Google Vertex AI (ADC), OpenRouter, DeepSeek, xAI, Groq, Mistral, Together, Fireworks, Cerebras, Perplexity, GitHub Models, GitHub Copilot, Cohere, Hugging Face |
| Gateways | Azure OpenAI, Bedrock-compatible, Vertex-compatible (you supply the endpoint) |
| Local | Ollama, LM Studio, llama.cpp, vLLM |
| Template | `custom`: any OpenAI-compatible endpoint you supply |

### Capability registry

The capability registry records chat/tools/reasoning/image support and context
budget per route. `/api/v1/models`, the desktop selector, and swarm routing read
that registry; a route is not advertised for a capability its wire driver does
not implement.

Relay routes must echo the requested model. A mismatch is rejected without
echoing the upstream value.

---

## 3. Wire dialects

All five native wire dialects are implemented in pure Rust:

| Wire | Endpoint | Notes |
|---|---|---|
| `openai_chat` | `POST /chat/completions` | SSE merge, reasoning content, tool calls; also used for Ollama OpenAI-compatible `/v1` |
| `openai_responses` | `POST /responses` | system lifted to `instructions`, reasoning summaries |
| `anthropic_messages` | `POST /messages` | prompt caching fields, extended-thinking budgets |
| `gemini_native` | `POST /models/{model}:generateContent` | system instruction, function declarations, native `functionResponse`, `thoughtSignature` round-trip, thinking budget, cached token usage |
| `vertex` | `POST /v1/projects/{project}/locations/{location}/publishers/google/models/{model}:generateContent` | global and regional endpoints, Google Cloud ADC/OAuth2 Bearer token with in-memory cache, shared Gemini body/response upgrades |

### Google Vertex AI ADC and live smoke matrix

Vertex auth uses one of:

- `GOOGLE_APPLICATION_CREDENTIALS` service-account JSON key (RS256 JWT exchange),
- `~/.config/gcloud/application_default_credentials.json` authorized_user refresh token,
- `gcloud auth application-default print-access-token` fallback.

Project comes from `GOOGLE_CLOUD_PROJECT` / `VERTEX_PROJECT` / ADC `project_id`;
location comes from `GOOGLE_CLOUD_LOCATION` / `VERTEX_LOCATION` (default `global`).

Live smoke matrix for reviewers with a real Google Cloud project:

```bash
export GOOGLE_CLOUD_PROJECT="your-project"
export GOOGLE_CLOUD_LOCATION="global"   # or us-central1 / europe-west4
# Option A: export GOOGLE_APPLICATION_CREDENTIALS=/path/to/service-account.json
# Option B: gcloud auth application-default login

fcode providers connect google-vertex      # uses ADC, no API key
fcode models                               # google-vertex routes should be ready
fcode run --model google-vertex/gemini-4-neon \
  "Reply with OK and one tool call to list_dir on the workspace."
# Repeat with google-vertex/gemini-4-hydrogen and google-vertex/gemini-4-carbon,
# regional and global locations, and a multi-turn tool call to verify
# functionResponse and thoughtSignature round-tripping.
```

Reasoning effort is carried as a `#variant` suffix (`#low` … `#ultra`) and mapped
to the provider's native budget/effort field. The suffix never reaches the model
id sent on the wire.

---

## 4. Explicit routing

A route is a `provider/model` string, for example `openai/gpt-5`,
`anthropic/claude-sonnet-4`, or `ollama/llama3.2:3b` for a local server. A
`#variant` suffix may follow. Selection is always visible:

- `--model` overrides `FCODE_MODEL` for `fcode run`.
- Otherwise the CLI resolves the first ready route.
- The config store can hold a default model; the workspace default overrides the
  global default.
- The engine journals every switch as `ModelChanged`; the swarm emits
  `RouteChanged { from, to, reason }`.
- With no ready route the CLI stops with an error pointing at
  `fcode providers connect <id>` instead of picking a provider on your behalf.

There is no hidden provider fallback.

### Key pools

`KeyPool` lets one provider hold several credentials without changing its route
or model allowlist:

| Strategy | Selection |
|---|---|
| `round_robin` | next key in order for each request |
| `priority_failover` | first healthy key, then the next on retryable failure |
| `least_used` | key with the fewest recent/in-flight uses |

A key that hits a retryable failure enters a cooldown and is skipped until it
expires. Rotation is surfaced in provider readiness; fcode never uses a key pool
to silently switch provider or model.

---

## 5. Custom providers

File: `~/.config/fcode/providers.toml`
Override: `FCODE_PROVIDERS_FILE=/path/to/providers.toml`

`fcode_provider::config_store` owns the user config files
`~/.config/fcode/{providers,workspaces,settings}.toml`. Provider, workspace, and
setting state stays in the user config directory; fcode writes no
`workspace/.fcode/` config clutter.

```toml
[providers.ollama]
base_url = "http://127.0.0.1:11434/v1"
wire = "openai_chat"
chat_models = ["llama3.2:3b"]
image_models = []

[providers.gateway]
base_url = "https://gateway.example.com/v1"
api_key_env = "GATEWAY_API_KEY"
wire = "gemini_native"
chat_models = ["model-a", "model-b"]
image_models = ["image-a"]
```

Rules:

- `base_url` must be HTTPS, or loopback HTTP (`127.0.0.1` / `localhost`).
- `api_key_env` names an environment variable; raw keys are never stored in TOML.
- `api_key_env` is optional only for loopback `http://` servers.
- `wire` is one of `openai_chat`, `openai_responses`, `anthropic_messages`, `gemini_native`, `vertex` (ADC for Vertex), or `ollama` (loopback alias for `openai_chat`).
- `chat_models` must be non-empty.
- A custom provider cannot reuse a built-in provider name.
- An explicit `providers.toml` entry wins over a preset with the same id.
- Running `fcode providers connect` with a different `base_url` requires an
  explicit `--key` or `--key-env`; stored keys for the old origin are dropped
  rather than sent to the new endpoint.

The desktop Settings panel writes this file through a validated Tauri command.
Restart the daemon to load changes.

---

## 6. Runtime behavior

```text
route parse -> allowlist -> governor -> HTTP -> JSON/SSE decode -> ModelStep
```

- Redirects are disabled.
- TLS is rustls.
- Request bodies are capped (`MAX_REQUEST_BYTES`).
- HTTP error bodies are withheld so an upstream cannot echo credentials.
- `Retry-After` is parsed for 429/502/503/504.
- `reasoning_content` is preserved across turns, including empty-but-present.
- Tool ids and arguments are preserved so the engine can replay tool messages.
- A `#variant` suffix in the UI label is stripped before the wire request; it is
  mapped to the provider reasoning/thinking effort hint and is not part of the
  model id. Per-session and per-prompt `model#variant` selection is supported.
- Default `max_tokens` is derived from the selected model catalog output limit
  and clamped to a safe range unless overridden per request or via
  `FCODE_MAX_TOKENS`.

---

## 7. Health and readiness

- `GET /api/v1/models` lists the allowlist, capability registry, and whether the
  provider has a credential.
- `GET /api/v1/providers` lists built-in and custom providers with readiness,
  including per-key cooldown state when a key pool is configured.
- `fcode models` and `fcode providers` print the same data.
- The desktop model selector disables routes whose provider is not ready.

Readiness means "a credential is present", not "a live request succeeded". Live
capability claims require execution evidence; the repository's live checks are
opt-in and never CI-faked.

---

## 8. Evidence commands

```bash
fcode doctor
fcode providers
fcode providers search <query>
fcode providers local
fcode providers connect <id> --key <KEY>
fcode models

# opt-in live turn on a local route (no key needed)
fcode run --model ollama/llama3.2:3b \
  "Read README.md and summarize the architecture in three bullets."
```

The test suite uses scripted transports; it does not require network access.
`cargo nextest run -p fcode-provider` covers allowlist, SSE, reasoning, tool-call
assembly, and sanitized errors.
