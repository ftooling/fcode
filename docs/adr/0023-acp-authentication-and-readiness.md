# ADR 0023: ACP authentication and model-readiness boundary

Status: accepted (v1.1.0)

## Context

`fcode acp` serves ACP v1 and v2 over stdio without a daemon dependency. It must
stay usable from editors and registries even when no provider is configured,
while still telling a compliant client how to run provider setup. ACP imposes
three constraints that meet here:

- a `terminal` authentication method may be advertised only when the client
  opted into terminal authentication during `initialize`;
- a non-empty v2 `authMethods` list requires both `auth/login` and
  `auth/logout`, and a prompt failure has different rules before and after the
  user message is inserted;
- terminal setup runs as a separate process, so an already-running ACP server
  does not automatically pick up newly stored provider configuration.

The server also resolves a model from `FCODE_MODEL`, the default model, and the
local provider catalog, and the built-in catalog can be usable through an
environment variable without any custom provider entry.

## Decision

1. **Conditional terminal authentication advertisement.** v1 reads
   `clientCapabilities.auth.terminal`; v2 reads `capabilities.auth.terminal`.
   Only when that capability is present does `initialize` advertise the
   `fcode-setup` terminal method (`args: ["--setup"]`), and only then does the
   `AUTH_REQUIRED` error data include it. Clients that did not opt in receive an
   empty or omitted `authMethods` list in both places.
2. **v2 authentication handlers match the advertised list.** Because a non-empty
   `authMethods` list requires both handlers, v2 implements `auth/login` and
   `auth/logout`. The only advertised method is terminal, which is not an
   `auth/login` flow, so `auth/login` rejects every method with `-32602`.
   `auth/logout` ends the current connection's authenticated state and returns
   `{}`; it never deletes stored provider keys or `providers.toml`. A new
   connection starts with a fresh state and can use the stored configuration.
3. **Readiness gates v2 insertion; v1 stays fail-closed.** `run_acp` resolves the
   model in this order: non-empty `FCODE_MODEL`, non-empty `DEFAULT_MODEL`, the
   first chat model of a ready built-in catalog provider (including `vultr`
   when `VULTR_INFERENCE_API_KEY` is present), then the first route of a ready
   custom provider (including a keyless loopback provider). If none resolves,
   the server stays up with `UnconfiguredExecutor`. v1 prompts fail with
   `-32000` `AUTH_REQUIRED`. v2 checks the executor before emitting `running`
   or `user_message`: an unready executor returns `-32000` with no insert
   updates. If an executor reports `Unconfigured` only after insertion, v2
   returns a successful response carrying the inserted `messageId` and ends
   foreground work with `idle`, `stopReason: "error"`, and `error.code: -32000`.
4. **A non-empty `FCODE_MODEL` is an explicit route choice.** It selects the
   engine executor without a separate credential readiness check, so a missing
   provider credential surfaces as an internal prompt error rather than
   `AUTH_REQUIRED`.
5. **Setup is terminal-local and persists across processes.** `fcode acp
   --setup` reuses the interactive `fcode providers connect` flow. Without a
   TTY it exits before starting the daemon and prints the non-interactive
   commands (`fcode providers connect <id>` or `--key-env <ENV>`). Stored
   configuration is picked up when the ACP client restarts the server, so
   clients must reconnect after terminal setup. A plain `fcode-acp` launch
   delegates to the sibling `fcode acp --protocol <1|2>` server so it uses the
   same configured executor; `--executor` remains an explicit protocol-test
   fixture and does not claim to be a configured product route.

## Why this shape

The alternative of advertising authentication only after a configured model is
detected would leave unconfigured clients with no protocol-visible guidance.
The alternative of deleting stored keys on `auth/logout` would destroy shared
multi-surface provider configuration to emulate a connection session. Keeping
logout connection-local and advertising terminal setup only to opted-in clients
respects both the protocol and the shared config store. Rejecting v2 prompts
before insertion avoids the client resending an already-displayed message after
setup, while the post-insertion error idle keeps the response contract valid for
executors that become unusable during a turn.

## Consequences

- Clients that do not advertise terminal auth see no authentication method, and
  `AUTH_REQUIRED` still explains the failure without offering a method they
  disabled.
- `auth/logout` is idempotent, leaves the configured provider intact, and makes
  subsequent prompts on the same connection return `AUTH_REQUIRED` until the
  client reconnects.
- An unconfigured server answers v2 prompts before inserting the user message;
  an executor that fails as unconfigured after insertion reports the failure
  only through the error idle state.
- Non-interactive terminal setup never dead-ends in `providers connect requires
  <id>`; callers get an actionable command immediately.

## Verification

- `crates/fcode-acp/tests/acp_stdio.rs` covers conditional advertisement for v1
  and v2, conditional `AUTH_REQUIRED` method data, v2 `auth/login` and
  `auth/logout` (including post-logout rejection and untouched config files),
  and the pre-insertion v2 rejection.
- `crates/fcode-acp/tests/v2_prompt_auth.rs` covers the after-insertion v2
  contract: successful `messageId`, matching `user_message`, and `idle` with
  `stopReason: "error"` and `error.code: -32000`.
- `crates/fcode-daemon/tests/acp_setup.rs` covers non-interactive `fcode acp
  --setup` guidance and proves no daemon starts.
- `crates/fcode-daemon/src/cli/ops.rs` unit tests cover the environment-keyed
  built-in route and keyless custom route; `crates/fcode-acp/src/main.rs` unit
  tests cover plain-launch delegation and explicit fixture selection.
