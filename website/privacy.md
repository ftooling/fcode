---
description: "See what fcode sends only when you opt in to diagnostics, what it never collects, and how local binaries stay free of trackers and ads."
tagline: "What fcode sends only when you opt in, and what stays on your machine."
---

# Privacy Policy

Last updated: 2026-12-26

`fcode` is a local-first native coding-agent harness maintained by `ftooling`. This policy covers v1.0.10 and explains what diagnostics can leave your machine, why they exist, and the controls you have.

## Summary

- **Local fcode binaries are 100% tracker-free; this documentation website uses privacy-configured Microsoft Clarity analytics.**
- Telemetry is **opt-in** and disabled by default.
- There is **no session replay**, no prompt collection, no source-code collection, and no personal profile or email identification.
- Optional anonymous diagnostics are processed in the **EU Cloud** at `eu.i.posthog.com` with **IP anonymization** (`$ip: null`), `$geoip_disable: true`, `$process_person_profile: false`, and a stable pseudonymous installation identifier (a one-way SHA-256 of the host name and config path, truncated to 24 hex characters).
- `DO_NOT_TRACK=1` and `FCODE_TELEMETRY=0` disable all diagnostics globally, even if a settings toggle is enabled.
- Local usage accounting, history, sessions, and configuration stay on your machine unless you explicitly export or share them.

## What is collected (opt-in only)

The diagnostics toggle sends a small set of strictly anonymous events with non-PII properties only:

| Event | When | Safe properties |
|---|---|---|
| `app_started` | fcode starts | `surface`, `os`, `arch`, `version`, `app_mode` |
| `session_created` | an agent session is created | `surface`, `os`, `arch`, `version`, `app_mode` |
| `provider_connected` | a provider is saved or imported | `surface`, `os`, `arch`, `version`, `app_mode` |
| `command_executed` | an approved tool command runs | `surface`, `os`, `arch`, `version`, `app_mode` |
| `update_checked` | an update check runs | `surface`, `os`, `arch`, `version`, `app_mode` |
| `turn_completed` | one agent turn finishes or fails | aggregate numbers and enum labels only: `input_tokens`, `cached_input_tokens`, `output_tokens`, `step_count`, `stop_reason` (`completed`, `max_steps_reached`, `cancelled`, `error`), `duration_ms`, `permission_mode` (`ask`, `plan`, `auto-edit`, `swarm-auto`, `approval-required`, `auto-accept-edits`, `auto`, `full-access`), `surface` (`cli`, `tui`, `desktop`, `acp`, `daemon`, `mcp`, `unknown` fallback), masked `provider` (catalog ids only; any custom provider is sent as `custom`), `os`, `arch`, `version`, `app_mode` |
| `$exception` | crash reports are enabled and a reportable core error occurs | `error_category`, `provider_error_kind`, `http_status`, `surface`, `os`, `arch`, `version`, `environment`, `app_mode` |

Unknown event names and non-allowlisted properties are dropped before any network request is built. Numeric turn metrics must be non-negative integers, stop/permission/surface values are validated against fixed enums, and custom provider names are masked as `custom`. Error messages and crash fields are additionally scrubbed for keys, tokens, email addresses, and user paths.

## What is never collected

- Prompts, chat messages, attachments, or generated output
- Source code, diffs, file names, or workspace paths
- API keys, tokens, secrets, environment variables, or credentials
- Email addresses, names, usernames, or other personal data
- Session replay, screen recording, keystrokes, or clipboard contents
- Device fingerprints or hardware serial numbers

## Local binaries and this website

- **Local fcode binaries are 100% tracker-free.** They embed no analytics SDK, no advertising tracker, and no session replay, and they never load anything from this documentation site. The only optional network diagnostics are the opt-in anonymous PostHog events documented above, which are disabled by default and can be blocked globally with `DO_NOT_TRACK=1` or `FCODE_TELEMETRY=0`.
- **This documentation website uses privacy-configured Microsoft Clarity analytics** (project `zyxkvr3xge`) on `ftooling.dev/fcode` only. It measures anonymous page views and demo engagement in your browser and never runs inside a local binary.
- The Clarity loader is privacy-configured: it sends no request at all when Do Not Track (`navigator.doNotTrack`) or Global Privacy Control (`navigator.globalPrivacyControl`) is enabled, and it never sees prompts, source code, workspace paths, or account data. Website analytics stay separate from the optional product diagnostics described above.

## Your controls

- **Settings -> Privacy & Telemetry**: separate opt-in toggles for anonymous usage diagnostics and anonymous crash reports. Both are off by default.
- **Advanced local OTLP export**: optional export of local usage spans to your own OpenTelemetry collector. This is independent from PostHog diagnostics and stays off until configured.
- **Environment overrides**: set `DO_NOT_TRACK=1` or `FCODE_TELEMETRY=0` to block diagnostics egress globally.
- **Local bug reports**: `fcode bug-report`, Desktop "Report a Bug", and contextual "Report on GitHub" buttons on reportable core errors generate a PII-scrubbed draft that you can review before opening a GitHub issue. Missing API keys, rate limits, offline/DNS timeouts, and cancellations never show the report button.
- **Environment attribution**: every optional event carries `environment` (`dev`, `rc`, or `stable`) inferred from `FCODE_PROFILE` and prerelease version suffixes.

## Storage and retention

Local journals, telemetry ledgers, and configuration live in your local fcode data and config directories. You can inspect or export local usage data in Settings -> Privacy & Telemetry and remove local data at any time. Opt-in PostHog events are retained only as aggregate anonymous product-health metrics in the ftooling EU Cloud project.

## Contact

Questions about privacy can be sent to hello@ftooling.dev or opened as a documentation issue on GitHub. Security vulnerabilities should be reported privately according to `SECURITY.md`.
