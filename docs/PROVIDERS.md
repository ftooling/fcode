# fcode Providers

Status: v1.0.3. Code: `crates/fcode-provider`, `crates/fcode-daemon/src/provider_backend.rs`.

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
Connecting a provider still requires a preset, `fcode providers add <id>`, or an
explicit `providers.toml` entry, and scrubbed relays or deprecated models must
never appear in the shipped catalog.

### Presets

fcode ships 24 presets for user-supplied credentials. They are never selected
implicitly and they never reuse a built-in relay credential. The daemon registers
a preset when its environment variable is present; zero-key loopback presets are
always registered.

| Family | Presets |
|---|---|
| Cloud | OpenAI, Anthropic, Google Gemini, OpenRouter, DeepSeek, xAI, Groq, Mistral, Together, Fireworks, Cerebras, Perplexity, GitHub Models, GitHub Copilot, Cohere, Hugging Face |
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

All four wire dialects are implemented:

| Wire | Endpoint | Notes |
|---|---|---|
| `openai_chat` | `POST /chat/completions` | SSE merge, reasoning content, tool calls |
| `openai_responses` | `POST /responses` | system lifted to `instructions`, reasoning summaries |
| `anthropic_messages` | `POST /messages` | prompt caching fields, extended-thinking budgets |
| `gemini_native` | `POST /models/{model}:generateContent` | system instruction, function declarations, thinking budget |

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
  `fcode providers add <id>` instead of picking a provider on your behalf.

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
- `wire` is one of `openai_chat`, `openai_responses`, `anthropic_messages`, `gemini_native`.
- `chat_models` must be non-empty.
- A custom provider cannot reuse a built-in provider name.
- An explicit `providers.toml` entry wins over a preset with the same id.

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
  a client hint, not part of the model id.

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
fcode models

# opt-in live turn on a local route (no key needed)
fcode run --model ollama/llama3.2:3b \
  "Read README.md and summarize the architecture in three bullets."
```

The test suite uses scripted transports; it does not require network access.
`cargo nextest run -p fcode-provider` covers allowlist, SSE, reasoning, tool-call
assembly, and sanitized errors.
