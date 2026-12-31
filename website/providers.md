---
description: "Connect a model provider, store its key and choose which models fcode may use. Every route is explicit, with no silent fallback."
tagline: "Connect model providers, manage keys and set explicit model lists."
---

# Providers & Models

Status: v1.1.0. Model routing in fcode stays explicit, and two rules hold
everywhere:

1. **Explicit model lists**: every provider carries its own list of model ids.
   A route that is not on the list fails with `ModelNotAllowed` before any HTTP
   request is built.
2. **No hidden fallback**: a route change is either an explicit `RouteChanged`
   event or a user-visible error.

First launch needs no configuration: presets register from environment
credentials, loopback inference servers are probed automatically, and `/connect`
covers everything else.

## The `/connect` catalog

`/connect` opens a searchable catalog of 330 known providers: hosted APIs,
gateways, and local inference servers from the TUI. The same catalog backs the
Desktop provider wizard (`/providers` or **Connect Provider**). Each entry
supplies the base URL, one of the five wire protocols (`openai_chat`,
`openai_responses`, `anthropic_messages`, `gemini_native`, `vertex`), and the name of the
credential environment variable. Selecting an entry writes a `providers.toml`
record with an editable model list; nothing is registered until a credential
exists (or the server is loopback). The CLI walks the same catalog with
`fcode providers search <query>` and `fcode providers connect <id>`.

<figure class="shot">
  <img src="/demo/fcode-desktop-provider-wizard-dark.webp" width="846" height="912" alt="fcode desktop provider wizard titled Connect a provider, with a local servers group of five entries and a popular catalog group of twelve providers including Ollama, Anthropic, OpenAI, Google Gemini, OpenRouter and Amazon Bedrock, which is marked Unavailable with a note explaining its wire dialect is not implemented in native Rust." loading="lazy" decoding="async" />
  <figcaption>The Desktop provider wizard, the same /connect catalog from the TUI, split into local servers and popular providers.</figcaption>
</figure>

<ProviderCatalog locale="en" />

## Common routes

| Provider | Route example | Credential |
|---|---|---|
| OpenAI | `openai/gpt-5.2` | `OPENAI_API_KEY` |
| Anthropic | `anthropic/claude-sonnet-4-5` | `ANTHROPIC_API_KEY` |
| Google Gemini | `gemini/gemini-2.5-pro` | `GEMINI_API_KEY` |
| OpenRouter | `openrouter/<vendor>/<model>` | `OPENROUTER_API_KEY` |
| DeepSeek | `deepseek/deepseek-chat` | `DEEPSEEK_API_KEY` |
| Groq | `groq/<model>` | `GROQ_API_KEY` |
| Ollama | `ollama/qwen2.5-coder:7b` | none (loopback) |
| LM Studio | `lmstudio/<model>` | none (loopback) |
| vLLM | `vllm/<model>` | none (loopback) |
| OpenAI-Compatible Custom | `gateway/model-a` | `GATEWAY_API_KEY` |

Model lists on presets are editable defaults, not a security boundary. A custom
provider must declare `chat_models` explicitly, and the route is always
`provider/model`.

## Multi-key KeyPool

The KeyPool manages multiple API keys with automatic failover strategies:

- `round_robin`: cycles through available keys sequentially
- `priority_failover`: uses the highest-priority key that is healthy
- `least_used`: selects the key with the fewest recent requests
- Automatic cooldown: keys that return errors are cooled down and excluded temporarily

KeyPool configuration is stored in `~/.config/fcode/workspaces.toml` (isolation:
per-workspace, never polluting the workspace `.fcode/` directory). Global keys
live in `~/.config/fcode/providers.toml`.

### Example KeyPool config

```toml
# ~/.config/fcode/providers.toml: global key pool
[providers.keypool]
mode = "round_robin"        # round_robin | priority_failover | least_used
cooldown_seconds = 300      # how long a key is excluded after an error

[[providers.keypool.keys]]
name = "openai-primary"
api_key_env = "OPENAI_API_KEY"
base_url = "https://api.openai.com/v1"
wire = "openai_responses"

[[providers.keypool.keys]]
name = "openrouter-fallback"
api_key_env = "OPENROUTER_API_KEY"
base_url = "https://openrouter.ai/api/v1"
wire = "openai_chat"
```

## Provider presets

Presets are ready-made configurations for credentials **you** supply. They are
never selected implicitly and their model lists are editable defaults rather
than a security boundary.

A preset registers when its credential environment variable is present, or
immediately for the zero-key loopback servers. An explicit `providers.toml` entry
with the same name always wins. Set `FCODE_DISABLE_PRESETS=1` to skip preset
registration entirely.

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

That is 19 credential presets (including three gateway templates), one ADC
preset (`google-vertex`), one `custom` template, and 4 zero-key loopback
servers: 25 in total. The `/connect` catalog carries the rest of the 330 entries
as templates over the same five wire protocols.

Notes:

- **`azure-openai`, `bedrock-gateway`, and `vertex-gateway` ship without a base
  URL.** They are templates: copy them into `providers.toml` with your endpoint
  and deployment names before they can register.
- **Zero-key loopback presets** (`ollama` on `127.0.0.1:11434`, `lmstudio` on
  `1234`, `llamacpp` on `8080`, `vllm` on `8000`) register without a credential
  and are expected to run on this machine.
- **Model lists are editable defaults**, for example `openai` ships
  `gpt-5.2`, `gpt-5.2-mini`, `gpt-4.1`, `o4-mini`; `anthropic` ships
  `claude-sonnet-4-5`, `claude-opus-4-1`, `claude-haiku-4-5`; `ollama` ships
  `qwen2.5-coder:7b`, `llama3.3:70b`, `deepseek-r1:8b`.
- **KeyPool integration**: presets can be combined with the multi-key KeyPool
  for automatic failover and load balancing.
- Once registered, a preset is addressed like any other route:
  `openai/gpt-5.2`, `ollama/qwen2.5-coder:7b`, `anthropic/claude-sonnet-4-5`.

## Custom providers

File: `~/.config/fcode/providers.toml` · override with
`FCODE_PROVIDERS_FILE=/path/to/providers.toml`

```toml
[providers.ollama]
base_url = "http://127.0.0.1:11434/v1"
api_key_env = "OLLAMA_API_KEY"      # optional for loopback servers
wire = "openai_chat"                # openai_chat | openai_responses |
                                    # anthropic_messages | gemini_native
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
- A custom provider cannot take a built-in preset name.
- `wire` defaults to `openai_chat`; supported values are `openai_chat`, `openai_responses`, `anthropic_messages`, `gemini_native`, `vertex` (ADC), and `ollama` (loopback alias for `openai_chat`). Unsupported catalog wires (Bedrock, Azure, Vertex Anthropic rawPredict) are visibly marked unavailable.
- The route is `provider/model`, for example `ollama/llama3.2:3b`.
- The desktop Settings panel writes this file through a validated Tauri command.
  Restart the daemon to load changes. The same panel imports providers from
  existing AI CLI configs and deletes saved providers through the shared daemon
  APIs.

## Request path

```text
route parse -> model list check -> governor -> HTTP -> JSON/SSE decode -> ModelStep
```

- Redirects are disabled; TLS is rustls.
- Request bodies are capped (`MAX_REQUEST_BYTES`).
- HTTP error bodies are withheld so an upstream cannot echo a credential.
- `Retry-After` is parsed for 429/502/503/504.
- `reasoning_content` is preserved across turns, including empty-but-present.
- Tool ids and arguments are preserved so the engine can replay tool messages.
- A `#variant` suffix in the route label (for example `#high` from the desktop
  reasoning pill) is stripped before the wire request; it is a client hint, not
  part of the model id.
- Default `max_tokens` is derived from the selected model catalog output limit and clamped to 512..=65536 unless overridden per request or via `FCODE_MAX_TOKENS`.
- **KeyPool**: the governor selects the next available key based on the configured
  strategy before building the HTTP request.

No tool executes in the provider layer: it returns one `ModelStep` to the engine.

## Health and readiness

```bash
fcode doctor      # data dir, daemon, credentials, sibling binaries
fcode providers   # configured providers with readiness
fcode models      # ready providers, routes and capability
```

The same data is served by `GET /api/v1/providers` and `GET /api/v1/models`.
The desktop model selector disables routes whose provider is not ready.

::: warning Readiness is not a live request
"A credential is present" is all `ready` means. Live capability claims require
execution evidence; the repository's live checks are opt-in and never CI-faked.
:::

## Evidence commands

```bash
fcode doctor
fcode providers
fcode models

# opt-in live turn against a local server
fcode run --model ollama/qwen2.5-coder:7b \
  "Read README.md and summarize the architecture in three bullets."
```

The test suite uses scripted transports and real SQLite journals; it does not
require network access. `cargo nextest run -p fcode-provider` covers the model
lists, SSE merge, reasoning preservation, tool-call assembly, and sanitized
errors.


## Two-step setup and Vertex AI

Pick a provider on step 1 (detected local servers on top, popular and searchable
catalog below), then paste an API key or use one-click connect for local servers
and Vertex AI ADC on step 2, and press **Connect & Test**. Advanced controls
(Base URL, wire, multi-key pool, headers, models) are in the collapsible
**Advanced / Manual Edit** section. CLI `fcode providers connect` and TUI
`/connect` share the same manual flags (`--base-url`, `--wire`, `--models`,
`--key`, `--key-env`). CLI, TUI, and Desktop all call the same
daemon endpoints, so capabilities are identical.

Google Vertex AI uses Application Default Credentials instead of a static key:
`GOOGLE_APPLICATION_CREDENTIALS` service-account JWT, gcloud
`application_default_credentials.json` authorized_user refresh token, or
`gcloud auth application-default print-access-token`. Tokens are cached in
memory and refreshed before expiry. Endpoints support `global` and regional
locations; Gemini bodies round-trip `functionResponse` and `thoughtSignature`
and report cached and reasoning token usage.
