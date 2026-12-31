# ADR 0024: Serverless zero-data remote pairing

Status: accepted (v1.3.0)

Target: #125, #126

## Context

The daemon HTTP API is loopback-only by default. A non-loopback bind is
possible only when `FCODE_ALLOW_REMOTE_API=1` and a non-empty `FCODE_API_TOKEN`
are configured (`crates/fcode-daemon/src/main.rs`, `validate_http_bind`), and
every request passes through one shared guard (`crates/fcode-daemon/src/http.rs`,
`loopback_guard`). The guard already checks the bearer token in constant time,
rejects cross-site browser requests through `Sec-Fetch-Site`, rejects non-loopback
or unknown `Origin` values, and accepts only exact loopback `Host` values
(`host_is_loopback`).

That model is not enough for a second device:

- The remote bind opt-in is currently unusable over a real network because
  `loopback_guard` rejects any non-loopback `Host` header even after a valid
  token is presented. The bind check in `main.rs` and the host check in
  `http.rs` disagree, so a Tailscale, LAN, or tunnel client that sends its real
  host name receives `403 loopback_only`.
- The only remote credential is one process-wide static bearer token from the
  environment. There is no per-device identity, expiry, scope, revocation,
  pairing record, or remote actor audit trail.
- Browser `EventSource` cannot attach an `Authorization` header, and the daemon
  does not send permissive CORS headers. A remote browser client needs a
  transport and auth model designed for that constraint.
- The HTTP API is high privilege. It can submit prompts, cancel turns, resolve
  approvals, change permission mode, read session history, and request daemon
  shutdown. Remote access must not turn that surface into an anonymous or
  account-shared control plane.

Issue #125 asks for off-by-default remote session access from another device,
with no account and no hosted service that can read a session, a one-time
short-lived pairing code, per-device revocable keys, and an accepted threat
model before code. Issue #126 asks for a web client for paired devices after
pairing exists.

## Goals

- Remote access is off by default and local-only behavior remains unchanged.
- No fcode-hosted relay server, no user account, and no server-side stored
  session content are required.
- Session content is end-to-end encrypted between the paired device and the
  user's daemon. Relays or tunnels may route bytes, but they must not be able to
  read prompts, file contents, tool output, approvals, or transcripts.
- Pairing does not require a QR code. The first contact may use a copied
  one-time link or an explicit local-network address, but trust is established by
  a short code and host confirmation, not by the link alone.
- Every remote device has its own key, scope, and revocation path. Revoking a
  device blocks the next connection and ends active remote sessions for that
  device.
- The design keeps the existing local journal, approval, and permission model as
  the source of truth.

## Decision

### 1. Transport

The primary transport is an `iroh` endpoint in the daemon using end-to-end
encrypted QUIC connections. The default discovery path uses iroh relay
discovery for zero-setup connectivity. A user may select a self-hosted
`iroh-relay`, disable public relays, or use an explicit LAN address.

Fallback transports are explicit user-owned paths: a local WebSocket bridge over
LAN, Tailscale, or an SSH tunnel. These fallbacks exist for environments where
iroh relay discovery is not acceptable or where a browser client needs a plain
WebSocket before iroh WASM is ready. They do not require an fcode-hosted
service.

The relay is a routing service, not a data store. It can observe connection
metadata (source and destination addresses, timing, byte counts, and connection
lifetime). It must not receive plaintext session content.

### 2. Phase 1 prerequisite: remote bind guard

Before any remote transport is documented as supported, the daemon must make
the existing HTTP remote opt-in internally consistent:

- `validate_http_bind` remains the startup gate: non-loopback binds require
  `FCODE_ALLOW_REMOTE_API=1` and a non-empty `FCODE_API_TOKEN`.
- `loopback_guard` must distinguish local loopback mode from explicit
  token-authenticated remote mode. When remote API mode is enabled and a valid
  bearer token is required, the guard must not reject a non-loopback `Host`
  solely because it is not loopback.
- Browser protections remain in place. `Sec-Fetch-Site: cross-site` is still
  rejected. `Origin` remains an exact allowlist check (`origin_is_allowed`) and
  no permissive CORS headers are added.
- The static bearer token remains a temporary compatibility path for controlled
  tunnels and tests. It is not the final device identity model for #125.

This bug fix is prerequisite work because the current code advertises an opt-in
that cannot complete a normal remote request.

### 3. Pairing and key lifecycle

Pairing is a one-time, short-lived, host-confirmed flow:

1. The local operator runs `fcode remote pair` on the host. The daemon creates a
   pairing record with a random pairing id, an 8-digit SPAKE2 code, a short TTL,
   and a one-attempt budget with throttling.
2. The command prints a copied one-time pairing link that contains only the
   endpoint/contact information needed to reach the daemon and the pairing id.
   The link does not carry the SPAKE2 code, a bearer token, or a device private
   key. The 8-digit code is displayed separately for manual entry.
3. The remote device starts the SPAKE2 exchange and proves possession of the
   code. The host and device derive the same confirmation value and display a
   short confirmation fingerprint. The host daemon accepts the pairing only
   after local confirmation.
4. On success, the remote device generates a per-device Ed25519 identity key
   locally. The daemon stores only the device public key, device id, label,
   scope, creation time, last-seen time, and revocation state in local
   SQLite/config data owned by the daemon. Private keys never leave the device.
5. Later connections authenticate with the device key over the encrypted iroh
   QUIC session. The SPAKE2 code is invalid after first successful use or TTL
   expiry.

Device lifecycle commands are local owner operations:

- `fcode remote devices` lists paired devices and scopes.
- `fcode remote revoke <device-id>` revokes a device immediately.
- Revocation removes or disables the stored public key, closes active sessions
  for that device, and prevents future handshakes.
- Key rotation requires a new pairing flow; there is no silent key replacement.

### 4. Authorization and scopes

Remote devices receive the smallest scope needed:

- `read`: list sessions, read snapshots, and follow event streams.
- `prompt`: `read` plus submitting prompts and canceling the device's own turn.
- `approval`: `prompt` plus resolving approval requests that are already
  eligible under the session's existing permission ceiling.

The daemon enforces scope on the server side. Remote mode does not create a new
permission bypass. Existing approval and sandbox rules still apply to tool
execution. Device management, provider configuration, plugin installation,
worktree mutation outside the selected session scope, and other security
configuration remain local-owner actions.

### 5. Threat model

| Threat | Risk | Mitigation |
| --- | --- | --- |
| Relay metadata visibility | A public or self-hosted relay can see endpoint addresses, timing, and traffic volume. | Use end-to-end encrypted QUIC payloads; send no plaintext session content to relays; allow self-hosted relay, LAN, or SSH/Tailscale fallback; document metadata limits. |
| MITM during pairing | An attacker intercepts the pairing link or attempts to complete pairing first. | The copied link carries contact data only; SPAKE2 requires the separate 8-digit code; host confirmation compares a derived fingerprint; one-time record with short TTL. |
| SPAKE2 online brute force | An attacker guesses the 8-digit code over the network. | Short TTL, one active attempt budget per pairing record, rate limiting, exponential backoff, and automatic invalidation after repeated failures. |
| Stolen device key or lost device | A paired device can attempt to reconnect after theft or loss. | Per-device Ed25519 keys, local device registry, scoped capabilities, `fcode remote revoke <device-id>`, immediate session termination on revoke, no shared bearer token per fleet. |
| Host header confusion / DNS rebinding / CSRF | A browser or hostile DNS name tricks the daemon into treating an external request as trusted. | Keep `Sec-Fetch-Site` rejection, exact `Origin` parsing, no permissive CORS, constant-time token comparison for legacy mode, and make remote HTTP host handling an explicit authenticated mode instead of the loopback-only default path. |
| Replay or stale pairing data | An attacker reuses an old pairing link or handshake transcript. | Pairing records are single-use and time-limited; device auth uses fresh authenticated handshakes; revoked device ids are rejected before session access. |
| Session or worktree escape | A remote device reaches files or sessions outside its intended scope. | Scope checks run in the daemon; session ids are explicit; local worktree mutation locks and existing sandbox/path policy remain authoritative; remote actions do not bypass worktree ownership or approval checks. |
| Local-only secret exposure | Remote mode accidentally exposes local config or provider secrets. | Device registry stores public keys only; provider secrets remain in local config stores; remote APIs return redacted device/session metadata, never private keys or provider secrets. |

## Consequences

- #125 can ship as a small daemon/client feature without creating an fcode user
  account system or a hosted session backend.
- The existing loopback-only desktop and local CLI paths remain the default and
  keep their current security posture.
- The implementation must add new daemon state for device identity, pairing
  records, audit events, and revocation.
- Browser support needs a deliberate transport choice. The first remote web
  client can use the explicit WebSocket bridge fallback while the iroh browser
  path is evaluated.
- Public relays reduce setup cost but do not provide metadata privacy. The docs
  must describe that limit plainly.

## Staged rollout

1. **Phase 1 (#125):** fix the `loopback_guard`/`validate_http_bind` mismatch,
   add the `fcode-remote` pairing protocol, device registry, scoped daemon auth,
   revocation, and audit events. Ship a CLI flow for pairing and a second-device
   session list/prompt/approval path over an explicit transport.
2. **Phase 2 (#126):** ship a static web client for paired devices. The client
   runs without an fcode backend, stores no session content by default, and uses
   the same device identity and scope rules.
3. **Phase 3 (follow-up):** evaluate iroh WASM/browser transport, QR-free LAN
   discovery UX, and mobile packaging after the pairing and threat model are
   proven by tests.

## Verification

- `bash scripts/check-source-language.sh`
- `bash scripts/check-repo-hygiene.sh`
- Unit and integration tests for pairing expiry, PAKE failure throttling,
  device revocation, scope enforcement, and loopback/remote host handling.
- Manual proof for issue #125: pair a second device, list sessions, answer an
  approval, revoke the device, and confirm access fails immediately.
