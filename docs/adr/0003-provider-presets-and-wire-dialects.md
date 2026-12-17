# ADR 0003: User provider presets and wire dialects

Status: accepted (v1.1.0)

## Context

v1.0.0 shipped three relay providers with a strict, live-verified allowlist. The
release asked for out-of-the-box presets for user-owned credentials and local
servers, including Anthropic Messages and Gemini native APIs, without weakening
the built-in gate.

## Decision

1. Keep the strict built-in relay gate and its canonical allowlist
   (`fcode-provider/src/policy.rs`) as the only built-in gate. A request to a
   built-in provider still passes `ModelPolicy::authorize` before an HTTP request
   is built.
2. Represent every additional provider as an explicit `ProviderId::Custom(name)`
   with an explicit model list. Presets are defaults, not an allowlist bypass.
3. Add `WireKind` with four dialects: `openai_chat`, `openai_responses`,
   `anthropic_messages`, and `gemini_native`. `DialectDriver` owns the
   Anthropic/Gemini/Responses conversion; `OpenAiChatDriver` remains the
   OpenAI-compatible path.
4. Allow an empty `api_key_env` only for loopback HTTP endpoints. Remote custom
   providers must name an environment variable. No secret is written to TOML.
5. Register a cloud preset only when its credential environment variable is
   present. Register zero-key loopback presets unconditionally. An explicit
   `providers.toml` entry wins over a preset with the same id.
6. Carry reasoning effort as a UI `#variant` suffix and map it to the provider's
   native field/budget; never send the suffix as part of the model id.

## Consequences

- The strict built-in security property is unchanged.
- Users can configure 20 presets without a code change; local servers work with
  no key.
- The provider surface is larger and needs per-dialect tests. The regression
  suite covers request mapping, response mapping, tool calls, usage, and the
  `openai_chat` rejection in `DialectDriver`.
- `providers.toml` grows a `wire` field; existing files remain valid and default
  to `openai_chat`.
