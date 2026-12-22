# Provider Matrix

This file summarizes the built-in provider gate. `docs/PROVIDERS.md` is the full
runtime guide.

The static built-in allowlist lives in `crates/fcode-provider/src/policy.rs`;
the constants there mirror this file, and a mismatch is a release blocker
covered by tests.

Everything that is not a built-in route reaches fcode as an explicit preset or
a custom `providers.toml` entry with its own model list:

| Family | Providers |
|---|---|
| Cloud | Anthropic, OpenAI, Google Gemini, Google Vertex AI (ADC), OpenRouter, DeepSeek, Groq, xAI, Mistral, Together, Fireworks, Cerebras, Perplexity, GitHub Models, GitHub Copilot, Cohere, Hugging Face |
| Gateways | Azure OpenAI and Bedrock-compatible templates (catalog entries marked unsupported; use a compatible gateway), Vertex-compatible gateway (you supply the endpoint) |
| Local | Ollama, LM Studio, llama.cpp, vLLM |

Model lists for those families come from the embedded models.dev catalog
snapshot (330 providers), reviewed before shipping: scrubbed relays and
deprecated models are excluded.

Routes are `provider/model`, for example `openai/gpt-5`,
`anthropic/claude-sonnet-4`, or `ollama/llama3.2:3b` for a local server.

All five wire dialects are supported: `openai_chat`, `openai_responses`,
`anthropic_messages`, `gemini_native`, and `vertex` (Google Cloud ADC).
Bedrock and Azure wire variants remain catalog-only and are marked
`supported: false` with an `unsupported_reason` in the provider API.

Rules:

1. Unlisted built-in models are rejected before HTTP with `ModelNotAllowed`.
2. Built-in relay routes must echo the requested model exactly.
3. OpenAI-compatible SSE must be merged; `reasoning_content` and tool calls are
   preserved.
4. Responses, Anthropic Messages, and Gemini native requests are converted by
   their dialect drivers; the system prompt is lifted where the wire requires it.
5. Custom providers in `providers.toml` carry their own explicit model list.
6. A route change surfaces as `ModelChanged` or `RouteChanged`; there is no
   silent fallback.
