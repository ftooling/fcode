# Security Policy

`fcode` executes local shell tools, edits repository files, hosts MCP/ACP transports, and stores provider credentials. Security reports are taken seriously and handled promptly.

## Supported versions

| Version | Supported |
|---|---|
| v1.0.x | yes |
| < v1.0.0 (pre-release) | no |

## Reporting a vulnerability

Do **not** open a public issue or pull request for security vulnerabilities. Report privately via:

1. **GitHub Private Vulnerability Reporting** under the **Security → Advisories → Report a vulnerability** tab of [`ftooling/fcode`](https://github.com/ftooling/fcode/security), or
2. Email **`security@ftooling.dev`** (PGP/details upon reply).

Include:

- Affected component and security impact
- Reproduction steps or proof of concept
- Exact version or commit SHA
- Whether local files, credentials, or external network access are involved
- Any suggested fix

## Response timeline

- Initial acknowledgment: within 48 hours
- Triage and remediation plan: within 5 business days
- Fix and coordinated advisory disclosure once verified

## In scope

- Credential redaction bypasses: logging, serializing, or returning full API keys in errors, `Debug` output, HTTP responses, telemetry, or workspace `.fcode/` files
- Path traversal, symlink escape, or workspace policy bypasses
- Shell sandbox/allowlist bypasses or secret leakage into subprocess environments
- Hidden provider routing fallbacks without an explicit visible route-change event
- SSRF or schema-lock bypasses in MCP (`rmcp`) or Remote MCP HTTP/SSE endpoints
- Approval-gate bypasses in `ask` or `plan` mode
- Cordis plugin capability boundary bypasses or unvalidated manifest execution
- Automation planner escaping configured workspace/permission boundaries
- Journal corruption, replay gaps, or unauthorized Tauri IPC / WebView sandbox escapes (e.g. Artifacts iframe CSP)

## Out of scope

- Attacks requiring an already compromised administrator session on the host
- Denial of service via arbitrarily huge local files without boundary escapes (still welcome as hardening reports)
- Upstream model provider outages or upstream model refusal behavior

## Security architecture

See [`docs/SECURITY_MODEL.md`](docs/SECURITY_MODEL.md) for the complete trust model and test coverage:

- **Global secret isolation:** provider keys, pools, and settings live strictly under `~/.config/fcode/` (`%APPDATA%\fcode\` on Windows), never inside project `.fcode/` folders.
- **Zero-egress diagnostics default:** telemetry and crash diagnostics default to off, honor `DO_NOT_TRACK=1` and `FCODE_TELEMETRY=0`, and scrub credentials, emails, URLs, and local paths before transmission.
- **Sandboxed preview & strict MCP boundaries:** Artifact HTML/SVG frames enforce `sandbox="allow-scripts"` (no `allow-same-origin`) with `default-src 'none'` CSP, and Remote MCP URLs are gated by `SsrfGuard`.
