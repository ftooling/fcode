---
name: fcode-growth-pulse
description: Run a safe, read-only and draft-only growth pulse covering SEO dashboards, Gmail inbox/replies, grant deadlines, external PRs, and contributor issues.
---

# fcode Growth Pulse

Track organic discovery, grants, and community health with zero spam and zero autonomous outreach sends.

## Procedure
1. Check live status of open external PRs (Awesome lists, This Week in Rust) and open `good first issue` / `help wanted` issues across `ftooling/*`.
2. Read Gmail inbox/sent/drafts strictly read-only for replies, verification notices, and grant updates; never duplicate existing outreach.
3. Draft-only policy: never run `gmail mutate send`, `reply`, `forward`, or `send-draft`. Save any proposed outreach as a draft with `gmail mutate create-draft --md --body-file`.
4. Review grant deadlines (such as NLnet) and free OSS program statuses in `.antigravity-ops/MARKETING_AND_GRANTS_LOG.md`.
5. Check GSC, Bing Webmaster, Ahrefs, Yandex, and Clarity statuses when browser access is available; log concrete next human actions in `.antigravity-ops/READY_FOR_HUMAN_SUBMIT.md`.
