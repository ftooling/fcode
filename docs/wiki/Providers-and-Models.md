# Providers and Models

fcode has two independent model boundaries, enforced in different places:

1. **Built-in allowlist**: the static gate in `crates/fcode-provider`. Checked
   at config load and again before every HTTP request; a miss is
   `ModelNotAllowed` with no network activity.
2. **User-declared providers**: presets and `providers.toml` entries. They
   carry their own explicit model list and never widen a built-in list.

There is no hidden fallback between providers. A route change is either an
explicit `RouteChanged` event or a user-visible error.

## The `/connect` catalog

fcode embeds a snapshot of the [models.dev](https://models.dev) catalog: 330
providers with base URLs, wire labels, key environment variables, and per-model
context, output, tool-call, and reasoning data. `/connect [query]` in the TUI
searches it with popular providers pinned first and prints the exact connect
instruction:

```bash
fcode providers connect <id>   # connect one catalog provider
```

The catalog is discovery data only. Nothing in it can receive a request until a
preset, `fcode providers connect <id>`, or an explicit `providers.toml` entry registers
it with a credential you supplied.

## Presets

Twenty-five presets cover the common providers with credentials **you** supply,
including native `google-vertex` (ADC, no API key).
They are never selected implicitly, never borrow another provider's credential,
and their model lists are editable defaults rather than a security boundary.

A preset registers when its credential environment variable is present, or
immediately for the zero-key loopback servers. An explicit `providers.toml`
entry with the same name always wins. Set `FCODE_DISABLE_PRESETS=1` to skip
preset registration entirely.

| Preset | Credential | Wire |
|---|---|---|
| `openai` | `OPENAI_API_KEY` | `openai_responses` |
| `anthropic` | `ANTHROPIC_API_KEY` | `anthropic_messages` |
| `gemini` | `GEMINI_API_KEY` | `gemini_native` |
| `google-vertex` | Google Cloud ADC (no API key) | `vertex` |
| `openrouter` | `OPENROUTER_API_KEY` | `openai_chat` |
| `deepseek` | `DEEPSEEK_API_KEY` | `openai_chat` |
| `xai` | `XAI_API_KEY` | `openai_chat` |
| `groq` | `GROQ_API_KEY` | `openai_chat` |
| `mistral` | `MISTRAL_API_KEY` | `openai_chat` |
| `together` | `TOGETHER_API_KEY` | `openai_chat` |
| `fireworks` | `FIREWORKS_API_KEY` | `openai_chat` |
| `cerebras` | `CEREBRAS_API_KEY` | `openai_chat` |
| `perplexity` | `PERPLEXITY_API_KEY` | `openai_chat` |
| `github-models` | `GITHUB_TOKEN` | `openai_chat` |
| `github-copilot` | `GITHUB_TOKEN` | `openai_chat` |
| `cohere` | `COHERE_API_KEY` | `openai_chat` |
| `huggingface` | `HF_TOKEN` | `openai_chat` |
| `azure-openai` | `AZURE_OPENAI_API_KEY` | `openai_chat` |
| `bedrock-gateway` | `BEDROCK_GATEWAY_API_KEY` | `openai_chat` |
| `vertex-gateway` | `VERTEX_GATEWAY_API_KEY` | `openai_chat` |
| `ollama` | none (loopback) | `openai_chat` |
| `lmstudio` | none (loopback) | `openai_chat` |
| `llamacpp` | none (loopback) | `openai_chat` |
| `vllm` | none (loopback) | `openai_chat` |
| `custom` | you supply the endpoint | `openai_chat` |

Notes:

- **`azure-openai`, `bedrock-gateway`, and `vertex-gateway` ship without a base
  URL.** They are templates: copy them into `providers.toml` with your endpoint
  and deployment names before they can register.
- **Model lists are editable defaults**, for example `openai` ships `gpt-5.2`,
  `gpt-5.2-mini`, `gpt-4.1`, `o4-mini`; `anthropic` ships `claude-sonnet-4-5`,
  `claude-opus-4-1`, `claude-haiku-4-5`; `ollama` ships `qwen2.5-coder:7b`,
  `llama3.3:70b`, `deepseek-r1:8b`.

Once registered, a provider is addressed like any other route:
`openai/gpt-5.2`, `ollama/qwen2.5-coder:7b`, `anthropic/claude-sonnet-4-5`.

## Local servers

Ollama, LM Studio, llama.cpp, and vLLM need no key and no manual entry when a
verified server is running. The zero-key loopback presets (`ollama` on
`127.0.0.1:11434`, `lmstudio` on `1234`, `llamacpp` on `8080`, `vllm` on
`8000`) register only after a strict HTTP 200 JSON response from the OpenAI
`/v1/models` endpoint with a `data` array of model objects carrying non-empty
`id` values. The daemon auto-selects the real served model id instead of the
placeholder `local-model`, and unrelated services on the same port (HTML, plain
text, 404, or JSON without the OpenAI model schema) are never registered.
Loopback detection is strict: `127.0.0.1`, `localhost`, and `[::1]` only; a
private-network address never counts as local. Model lists for a running local
server can also be refreshed with `POST /api/v1/providers/{id}/discover`, so a
model you pulled this morning is routable without touching a config file. If no
cloud key and no verified local server are available, run `/connect` in the TUI
or check `fcode doctor`.

## Key pools

One provider can hold several credentials without changing its route or model
allowlist. Stored keys live in `providers.toml`; the pool rotates them per
request:

| Strategy | Selection |
|---|---|
| `round_robin` | next key in order for each request |
| `priority_failover` | first healthy key, then the next on retryable failure |
| `least_used` | key with the fewest recent/in-flight uses |

A key that hits a retryable failure enters a cooldown and is skipped until it
expires. Rotation shows up in `fcode providers` readiness; fcode never uses a
key pool to silently switch provider or model.

## Custom providers

File: `~/.config/fcode/{providers,workspaces,settings}.toml` · override with
`FCODE_PROVIDERS_FILE=/path/to/providers.toml`

```toml
[providers.ollama]
base_url = "http://127.0.0.1:11434/v1"
api_key_env = "OLLAMA_API_KEY"      # optional for loopback servers
wire = "openai_chat"                # openai_chat | openai_responses |
                                    # anthropic_messages | gemini_native | vertex | ollama
chat_models = ["llama3.2:3b"]
image_models = []

[providers.gateway]
base_url = "https://gateway.example.com/v1"
api_key_env = "GATEWAY_API_KEY"
wire = "openai_chat"
chat_models = ["model-a", "model-b"]
image_models = ["image-a"]
```

Rules enforced at load time:

- `base_url` must be HTTPS, or loopback HTTP (`127.0.0.1` / `localhost`).
- `api_key_env` names an environment variable; raw keys are never stored in
  TOML. It may be omitted only for a loopback server.
- `chat_models` must be non-empty.
- A custom provider cannot reuse a built-in provider name.
- `wire` defaults to `openai_chat`; an unknown value fails the load.
- The route is `provider/model`, for example `ollama/llama3.2:3b`.

The desktop Settings panel writes this file through a validated Tauri command,
and the same file is editable through the raw config editor
(`PUT /api/v1/config/raw?kind=providers`). Restart the daemon to load changes.

## Image attachments

A prompt turn can carry images next to its text. The desktop composer accepts
pasted or dropped images and sends them as base64 entries in the prompt body;
the text may then be empty, and the model receives a fixed inspection
instruction instead of a blank message. Whatever the client, the engine checks
every attachment before the turn is reserved:

| Limit | Value |
|---|---|
| Images per turn | 4 |
| Decoded bytes per image | 8 MiB |
| MIME types | `image/png`, `image/jpeg`, `image/webp`, `image/gif` |
| Encoding | base64, no data-URL prefix |

A violating attachment fails as `InvalidRequest` with nothing journaled. The
size check bounds the decoded bytes from the base64 length, so oversized
payloads are rejected before decoding.

Images are a property of the turn, not of routing. They reach exactly the
route you selected, and the provider layer serializes them for that wire (an
OpenAI-style content-part array with one `image_url` data URL per image, and
the equivalent for the other dialects). Providers declare their image-capable
models in `image_models`, and `fcode models` prints per-route capability, so
attaching to a route that cannot take images is visible before it becomes a
model error.

## Routing

Selection is always visible:

- `--model` overrides `FCODE_MODEL` for `fcode run`.
- Otherwise the first ready route wins; with no ready route the CLI stops and
  points at `fcode providers connect <id>`.
- The config store can hold a default model; the workspace default overrides
  the global one.
- The engine journals every switch as `ModelChanged`; the swarm emits
  `RouteChanged { from, to, reason }`.

## Request path

```text
route parse -> allowlist -> governor -> HTTP -> JSON/SSE decode -> ModelStep
```

- Redirects are disabled; TLS is rustls.
- Request bodies are capped (`MAX_REQUEST_BYTES`).
- HTTP error bodies are withheld so an upstream cannot echo a credential.
- `Retry-After` is parsed for 429/502/503/504.
- `reasoning_content` is preserved across turns, including empty-but-present.
- Tool ids and arguments are preserved so the engine can replay tool messages.
- Relay routes must echo the requested model; a mismatch is rejected without
  echoing the upstream value.
- A `#variant` suffix in the route label (for example `#high` from the desktop
  reasoning pill) is stripped before the wire request; it is a client hint, not
  part of the model id.
- `FCODE_MAX_TOKENS` sets the per-request output cap (default `8192`).

No tool executes in the provider layer: it returns one `ModelStep` to the
engine.

## Health and readiness

```bash
fcode doctor      # data dir, daemon, credentials, sibling binaries
fcode providers   # built-in and custom providers with readiness
fcode models      # allowlist revision, ready providers, routes and capability
```

The same data is served by `GET /api/v1/providers` and `GET /api/v1/models`,
including per-key cooldown state when a key pool is configured. The desktop
model selector disables routes whose provider is not ready.

::: warning Readiness is not a live request
"A credential is present" is all `ready` means. Live capability claims require
execution evidence; the repository's live checks are opt-in and never
CI-faked.
:::

## Evidence commands

```bash
fcode doctor
fcode providers
fcode models

# opt-in live turn on a local route (no key needed)
fcode run --model ollama/llama3.2:3b \
  "Read README.md and summarize the architecture in three bullets."
```

The test suite uses scripted transports and real SQLite journals; it does not
require network access.

## See also

- [Extensions](Extensions-MCP-Plugins-Skills): connectors and MCP servers.
- [Swarm Orchestration](Swarm-Orchestration): which routes the plan, critic,
  and workers use by default.
- [Troubleshooting](Troubleshooting): `ModelNotAllowed` and missing credentials.
