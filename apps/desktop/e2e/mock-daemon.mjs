// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Browser-side deterministic daemon mock for Playwright geometry and visual
// tests. The real WebView2 suite talks to the live Rust daemon instead.

export function mockDaemon() {
  const params = new URLSearchParams(location.search);
  const scenario = params.get("scenario") ?? "welcome";
  const isVisuals = scenario === "visuals" || scenario === "visuals-clean";
  const isCleanVisuals = scenario === "visuals-clean";
  const releaseVersion = params.get("version") ? params.get("version") : "1.0.6";
  const cleanModel = "demo/local-model";
  const cwd = isVisuals ? "/workspace/acme-api" : "/workspace/fcode";
  const rawWorkspaceCwd = scenario === "verbatim"
    ? "\\\\?\\UNC\\wsl.localhost\\fcode-dev\\home\\user\\work\\fcode"
    : cwd;
  const repoName = cwd.split("/").pop() ?? "fcode";
  const now = Date.now();

  // Settings survive a same-context reload exactly like the daemon's persisted
  // settings file, while a fresh Playwright context starts from the v1.4.0
  // defaults below.
  const SETTINGS_KEY = "fcode-mock-settings";
  let persisted = {};
  try {
    persisted = JSON.parse(localStorage.getItem(SETTINGS_KEY) ?? "{}") ?? {};
  } catch {
    persisted = {};
  }
  const settings = {
    onboarding_completed: scenario !== "onboarding",
    diagnostics_enabled: false,
    crash_reports_enabled: false,
    update_check_enabled: true,
    update_channel: "stable",
    update_auto_download_enabled: true,
    telemetry_enabled: false,
    theme: "dark",
    locale: "en",
    formal_mascot: false,
    swarm_auto_routing: true,
    telemetry_otlp_endpoint: "",
  };
  if (typeof persisted.theme === "string") settings.theme = persisted.theme;
  if (persisted.locale === "en" || persisted.locale === "tr" || persisted.locale === "fa") settings.locale = persisted.locale;
  if (typeof persisted.diagnostics_enabled === "boolean") settings.diagnostics_enabled = persisted.diagnostics_enabled;
  if (typeof persisted.crash_reports_enabled === "boolean") settings.crash_reports_enabled = persisted.crash_reports_enabled;
  if (typeof persisted.update_check_enabled === "boolean") settings.update_check_enabled = persisted.update_check_enabled;
  if (persisted.update_channel === "stable" || persisted.update_channel === "rc") settings.update_channel = persisted.update_channel;
  if (typeof persisted.update_auto_download_enabled === "boolean") settings.update_auto_download_enabled = persisted.update_auto_download_enabled;
  if (typeof persisted.telemetry_enabled === "boolean") settings.telemetry_enabled = persisted.telemetry_enabled;
  if (typeof persisted.formal_mascot === "boolean") settings.formal_mascot = persisted.formal_mascot;
  if (typeof persisted.swarm_auto_routing === "boolean") settings.swarm_auto_routing = persisted.swarm_auto_routing;
  if (typeof persisted.telemetry_otlp_endpoint === "string") settings.telemetry_otlp_endpoint = persisted.telemetry_otlp_endpoint;
  // Every non-onboarding scenario starts with first-run setup completed.
  settings.onboarding_completed = scenario !== "onboarding";

  const persistSettings = () => {
    try {
      localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings));
    } catch {
      // Storage can be unavailable in hardened contexts; in-memory state still works.
    }
  };

  const BUNDLED_MCPS = [
    "fcode-filesystem",
    "fcode-git",
    "fcode-memory",
    "fcode-web",
    "fcode-diagnostics",
    "fcode-docs",
  ];
  const mcpServers = scenario === "empty-mcp"
    ? []
    : BUNDLED_MCPS.map((name) => ({
        name,
        id: name,
        command: `fcode internal-mcp ${name}`,
        scope: "global",
        enabled: true,
        bundled: true,
      }));

  const rootRepo = {
    name: repoName,
    path: rawWorkspaceCwd,
    relative_path: repoName,
    branch: "main",
    dirty: false,
    is_root: true,
  };
  const gitRepos = scenario === "multirepo"
    ? {
        ok: true,
        is_root_git: false,
        count: 3,
        repos: [
          { name: "EarthquakeSim", path: "/workspace/Websites/EarthquakeSim", relative_path: "EarthquakeSim", branch: "main", dirty: false, is_root: false },
          { name: "Memoryze", path: "/workspace/Websites/Memoryze", relative_path: "Memoryze", branch: "feat/v2", dirty: true, is_root: false },
          { name: "blog", path: "/workspace/Websites/blog", relative_path: "blog", branch: "main", dirty: false, is_root: false },
        ],
      }
    : { ok: true, is_root_git: true, count: 1, repos: [rootRepo] };

  let activeEnvironmentId = "local";
  const environments = [
    { id: "local", name: "Local", detail: "This Computer", kind: "local", source: "local" },
    { id: "wsl:Ubuntu-24.04", name: "wsl:Ubuntu-24.04", kind: "wsl", distro: "Ubuntu-24.04", source: "wsl" },
    { id: "ssh:prod-eu", name: "ssh:prod-eu", kind: "ssh", host: "198.51.100.10", user: "deploy", source: "ssh" },
  ];

  window.__FCODE_MOCK_PROGRESS = scenario === "update-progress"
    ? { phase: "downloading", percent: 42, latest_version: "v1.5.0", current_version: "1.0.6", channel: settings.update_channel }
    : null;
  const updateStatus = () => ({
    update_available: scenario === "update" || scenario === "update-progress",
    latest_version: scenario === "update" || scenario === "update-progress" ? "v1.5.0" : `v${releaseVersion}`,
    current_version: releaseVersion,
    channel: settings.update_channel,
    status: scenario === "update" || scenario === "update-progress" ? "update_available" : "up_to_date",
    notes_summary: scenario === "update" || scenario === "update-progress"
      ? "v1.5.0 · faster artifact previews, richer multi-repo discovery, and safer approvals."
      : `fcode v${releaseVersion} is the current release.`,
    notes: scenario === "update" || scenario === "update-progress"
      ? "## What's Changed\n\n### New Features\n\n- **Faster artifact previews** with sandboxed rendering\n- Rich multi-repo discovery ([#20](https://github.com/ftooling/fcode/pull/20))\n\n### Bug Fixes\n\n- Safer approvals and provider recovery"
      : "## What's Changed\n\n### Bug Fixes\n\n- **Provider recovery** and branch switching polish",
    release_url: scenario === "update" || scenario === "update-progress" ? "https://github.com/ftooling/fcode/releases/tag/v1.5.0" : `https://github.com/ftooling/fcode/releases/tag/v${releaseVersion}`,
    asset_name: scenario === "update" || scenario === "update-progress" ? "fcode_1.5.0_x64-setup.exe" : null,
  });

  const telemetrySummary = {
    total_requests: 42,
    total_input_tokens: 12000,
    total_output_tokens: 3400,
    total_errors: 0,
    avg_latency_ms: 180,
    p95_latency_ms: 420,
    by_model: { "mock-provider/mock-model-fast": 32, "mock-provider/mock-model-pro": 10 },
    by_operation: { chat: 30, tool: 8, swarm: 3, key_rotation: 1 },
    otlp_endpoint: settings.telemetry_otlp_endpoint,
    telemetry_enabled: settings.telemetry_enabled,
  };

  const IMPORT_SECRET_1 = "${IMPORT_SECRET_1}";
  const importScan = {
    sources: [
      { source: "claude", found: true, paths: ["~/.claude/settings.json"] },
      { source: "opencode", found: true, paths: ["~/.config/opencode/opencode.json"] },
      { source: "codex", found: false, paths: [] },
    ],
  };
  const importPreview = (sources) => ({
    sources: Array.isArray(sources) && sources.length > 0 ? sources : ["claude", "opencode"],
    providers: [
      { id: "anthropic", name: "Anthropic", base_url: "https://api.anthropic.com", ready: true },
    ],
    mcp_servers: [
      { name: "claude-filesystem", command: "npx @modelcontextprotocol/server-filesystem", scope: "global" },
    ],
    default_model: "claude-sonnet-4-20250514",
    diff: [
      "--- current settings",
      "+++ imported settings",
      "@@ providers @@",
      "+ provider anthropic",
      `+ api_key = ${IMPORT_SECRET_1}`,
      "+ default_model = claude-sonnet-4-20250514",
      "@@ mcp servers @@",
      "+ server claude-filesystem",
    ].join("\n"),
    warnings: [],
    conflicts: [],
  });

  const bugReport = (title, notes) => {
    const safeTitle = String(title || `Bug report: fcode v${releaseVersion}`);
    const details = String(notes ?? "").trim() || "Diagnostics are scrubbed before this preview is produced.";
    const markdown = [
      `# ${safeTitle}`,
      "",
      "## Environment",
      `- Version: ${releaseVersion}`,
      "- Workspace: /home/<USER>/workspace/fcode",
      "- Runtime: desktop mock",
      "",
      "## Notes",
      details,
    ].join("\n");
    return {
      ok: true,
      title: safeTitle,
      markdown,
      github_url: `https://github.com/ftooling/fcode/issues/new?title=${encodeURIComponent(safeTitle)}&body=${encodeURIComponent(markdown)}`,
    };
  };

  const wslCwd = "\\\\wsl.localhost\\fcode-dev\\home\\user\\work\\fcode";
  const sessions = [
    { id: "019b0000-0000-7000-8000-000000000001", title: isCleanVisuals ? "Add Retry-After header" : scenario === "visuals" ? "Add rate-limit middleware" : "fcode", status: "idle", model: isCleanVisuals ? cleanModel : "mock-provider/mock-model-fast", last_seq: isCleanVisuals ? 8 : 9, cwd: scenario === "wsl" ? wslCwd : rawWorkspaceCwd, updated_at: new Date(now - 120000).toISOString() },
    { id: "019b0000-0000-7000-8000-000000000002", title: isCleanVisuals ? "Document response headers" : scenario === "visuals" ? "Document API headers" : "terminal grid audit", status: "active", model: isCleanVisuals ? cleanModel : "mock-provider/mock-model-pro", last_seq: 4, cwd, updated_at: new Date(now - 3600000).toISOString() },
    { id: "019b0000-0000-7000-8000-000000000003", title: isCleanVisuals ? "Update rate limit tests" : scenario === "visuals" ? "swarm · release prep" : "swarm · provider docs", status: "completed", model: isCleanVisuals ? cleanModel : "mock-provider/mock-model-pro", last_seq: 22, cwd, updated_at: new Date(now - 86400000).toISOString() },
  ];
  if (scenario === "multiproject") {
    sessions.push({
      id: "019b0000-0000-7000-8000-000000000005",
      title: "Memoryze release notes",
      status: "idle",
      model: "mock-provider/mock-model-fast",
      last_seq: 2,
      cwd: "/workspace/Websites/Memoryze",
      updated_at: new Date(now - 7200000).toISOString(),
    });
  }
  const createdSession = {
    id: "019b0000-0000-7000-8000-000000000004",
    title: "fcode",
    status: "idle",
    model: "mock-provider/mock-model-fast",
    cwd: rawWorkspaceCwd,
    last_seq: 1,
  };
  // Lazy-session evidence: the array records every POST /api/v1/sessions.
  const sessionPosts = [];
  window.__FCODE_SESSION_POSTS = sessionPosts;
  window.__FCODE_PROMPT_POSTS = [];
  window.__FCODE_IMPORT_APPLY_BODIES = [];
  window.__FCODE_UPDATE_APPLIES = 0;
  const chatEvents = [
    { seq: 1, kind: { type: "session_started", data: { cwd, model: "mock-provider/mock-model-fast", title: "Harden approvals" } } },
    { seq: 2, kind: { type: "user_message", data: { text: "Add a typed approval card and prove the deny path." } } },
    { seq: 3, kind: { type: "assistant_message", data: { text: "I will add the card, wire it to the engine gate, and run the E2E suite.", reasoning: "The approval is journaled before dispatch.", model: "mock-provider/mock-model-fast", usage: { input_tokens: 1200, output_tokens: 340 } } } },
    { seq: 4, kind: { type: "tool_call_requested", data: { turn_id: "t1", call_id: "c1", tool: "edit_file", arguments: { path: "apps/desktop/src/main.ts" } } } },
    { seq: 5, kind: { type: "tool_call_completed", data: { call_id: "c1", ok: true, output: "applied 2 edit(s) to apps/desktop/src/main.ts (40 -> 42 lines)\n- 12 | const old = true;\n+ 12 | const next = true;\n+ 13 | const proof = true;" } } },
  ];
  const approvalEvent = { seq: 6, kind: { type: "approval_requested", data: { approval_id: "019b0000-0000-7000-8000-0000000000aa", turn_id: "t2", kind: "file_edit", summary: "edit_file · apps/desktop/src/main.ts", arguments: { path: "apps/desktop/src/main.ts", edits: [{ op: "replace", line: 12, text: "const next = true;" }] } } } };
  const markdownText = [
    "## v1.0.4 verification matrix",
    "",
    "| Tool | Status |",
    "| --- | --- |",
    "| Markdown | GFM table rendered |",
    "| Artifacts | Sandboxed preview |",
    "| Tool groups | Folded read calls |",
    "",
    "```js",
    "const verified = true;",
    "console.log(verified);",
    "```",
    "",
    "```html",
    "<!doctype html>",
    "<html><body><h1>Sandboxed artifact</h1><p>No same-origin access.</p></body></html>",
    "```",
    "",
    "```svg",
    '<svg xmlns="http://www.w3.org/2000/svg" width="160" height="48"><rect width="160" height="48" rx="8" fill="#5cc8c2"/><text x="80" y="29" text-anchor="middle" fill="#0e0f11" font-family="sans-serif" font-size="13">Artifact</text></svg>',
    "```",
  ].join("\n");
  const markdownEvents = [
    { seq: 1, kind: { type: "session_started", data: { cwd, model: "mock-provider/mock-model-fast", title: "Markdown & tool groups" } } },
    { seq: 2, kind: { type: "user_message", data: { text: "Render the v1.0.4 matrix and inspect twelve files." } } },
    { seq: 3, kind: { type: "assistant_message", data: { text: markdownText, reasoning: "Tables, fenced artifacts, and read-only calls are folded separately.", model: "mock-provider/mock-model-fast", usage: { input_tokens: 900, output_tokens: 420 } } } },
  ];
  let markdownSeq = 4;
  for (let index = 1; index <= 12; index += 1) {
    const callId = `read-${index}`;
    const file = `crates/fcode-core/src/file-${String(index).padStart(2, "0")}.rs`;
    markdownEvents.push({ seq: markdownSeq++, kind: { type: "tool_call_requested", data: { turn_id: "tm", call_id: callId, tool: "read_file", arguments: { path: file } } } });
    markdownEvents.push({ seq: markdownSeq++, kind: { type: "tool_call_completed", data: { call_id: callId, ok: true, output: `read ${file} (${index * 10} lines)` } } });
  }
  const dogfoodingEvents = [
    { seq: 1, kind: { type: "session_started", data: { cwd, model: "mock-provider/mock-model-fast", title: "Dogfooding tool groups" } } },
    { seq: 2, kind: { type: "user_message", data: { text: "Fetch docs and check git status." } } },
    { seq: 3, kind: { type: "assistant_message", data: { text: "Checking remote references and running checks.", model: "mock-provider/mock-model-fast", usage: { input_tokens: 1800, output_tokens: 460 } } } },
  ];
  let dogSeq = 4;
  for (let index = 1; index <= 5; index += 1) {
    const callId = `wf-${index}`;
    const ok = index !== 2;
    dogfoodingEvents.push({ seq: dogSeq++, kind: { type: "tool_call_requested", data: { turn_id: "td", call_id: callId, tool: "web_fetch", arguments: { url: `https://example.org/doc-${index}` } } } });
    dogfoodingEvents.push({ seq: dogSeq++, kind: { type: "tool_call_completed", data: { call_id: callId, ok, output: ok ? `fetched doc-${index}` : "HTTP 404" } } });
  }
  for (let index = 1; index <= 3; index += 1) {
    const callId = `rc-${index}`;
    dogfoodingEvents.push({ seq: dogSeq++, kind: { type: "tool_call_requested", data: { turn_id: "td", call_id: callId, tool: "run_command", arguments: { program: "git", args: ["status", "--short"] } } } });
    dogfoodingEvents.push({ seq: dogSeq++, kind: { type: "tool_call_completed", data: { call_id: callId, ok: true, output: "exit=0" } } });
  }
  // Same-model sync event (e.g. mode switch): must never produce a
  // `model switched · X → X` system note.
  dogfoodingEvents.push({ seq: dogSeq++, kind: { type: "model_changed", data: { from: "mock-provider/mock-model-fast", to: "mock-provider/mock-model-fast" } } });
  const acmeMarkdown = [
    "## Rate limiting plan for `acme-api`",
    "",
    "I added a token-bucket limiter and documented the response headers.",
    "",
    "| Route | Limit | Window |",
    "| --- | --- | --- |",
    "| `GET /v1/orders` | 120 req | 60 s |",
    "| `POST /v1/orders` | 30 req | 60 s |",
    "| `GET /healthz` | unlimited | - |",
    "",
    "```ts",
    "export function rateLimit({ capacity, refillPerSecond }: LimitOptions) {",
    "  const buckets = new Map<string, Bucket>();",
    "  return (key: string) => takeToken(buckets, key, capacity, refillPerSecond);",
    "}",
    "```",
    "",
    "Remaining work: add the deploy check once the rollout window is confirmed.",
  ].join("\n");
  const acmeEvents = [
    { seq: 1, kind: { type: "session_started", data: { cwd, model: "mock-provider/mock-model-fast", title: "Add rate-limit middleware" } } },
    { seq: 2, kind: { type: "user_message", data: { text: "Add a per-IP rate limiter to acme-api and document the headers." } } },
    { seq: 3, kind: { type: "assistant_message", data: { text: "I will inspect the request pipeline and middleware stack first.", reasoning: "Locate the Express app setup and existing response headers.", model: "mock-provider/mock-model-fast", usage: { input_tokens: 620, output_tokens: 140 } } } },
  ];
  let acmeSeq = 4;
  for (const [tool, target] of [
    ["read_file", "src/server.ts"],
    ["read_file", "src/routes/orders.ts"],
    ["search", "middleware"],
    ["list_dir", "src/middleware"],
  ]) {
    const callId = `acme-${acmeSeq}`;
    acmeEvents.push({ seq: acmeSeq++, kind: { type: "tool_call_requested", data: { turn_id: "ta", call_id: callId, tool, arguments: tool === "search" ? { query: "middleware" } : { path: target } } } });
    acmeEvents.push({ seq: acmeSeq++, kind: { type: "tool_call_completed", data: { call_id: callId, ok: true, output: `ok ${target}` } } });
  }
  for (const program of [["npm", ["test"]], ["npm", ["run", "lint"]]]) {
    const callId = `acme-cmd-${acmeSeq}`;
    acmeEvents.push({ seq: acmeSeq++, kind: { type: "tool_call_requested", data: { turn_id: "ta", call_id: callId, tool: "run_command", arguments: { program: program[0], args: program[1] } } } });
    acmeEvents.push({ seq: acmeSeq++, kind: { type: "tool_call_completed", data: { call_id: callId, ok: true, output: "passed" } } });
  }
  const editCallId = `acme-edit-${acmeSeq}`;
  acmeEvents.push({ seq: acmeSeq++, kind: { type: "tool_call_requested", data: { turn_id: "ta", call_id: editCallId, tool: "edit_file", arguments: { path: "src/middleware/rateLimit.ts" } } } });
  acmeEvents.push({ seq: acmeSeq++, kind: { type: "tool_call_completed", data: { call_id: editCallId, ok: true, output: "applied 2 edit(s) to src/middleware/rateLimit.ts (18 -> 22 lines)\n- 14 |   const limit = 60;\n- 15 |   const windowMs = 60_000;\n+ 14 |   const capacity = 120;\n+ 15 |   const refillPerSecond = 2;\n+ 16 |   const headers = { \"Retry-After\": \"1\" };\n+ 17 |   return rateLimit({ capacity, refillPerSecond, headers });" } } });
  acmeEvents.push({ seq: acmeSeq++, kind: { type: "assistant_message", data: { text: acmeMarkdown, reasoning: "Wire the limiter into the app, add headers, then verify the checks.", model: "mock-provider/mock-model-fast", usage: { input_tokens: 1480, output_tokens: 420 } } } });
  const cleanEvents = [
    { seq: 1, kind: { type: "session_started", data: { cwd, model: cleanModel, title: "Add Retry-After header" } } },
    { seq: 2, kind: { type: "user_message", data: { text: "Add a Retry-After header to the rate limiter and run the tests." } } },
    { seq: 3, kind: { type: "assistant_message", data: { text: "", model: cleanModel } } },
    { seq: 4, kind: { type: "tool_call_requested", data: { turn_id: "tc", call_id: "clean-read", tool: "read_file", arguments: { path: "src/middleware/rateLimit.ts" } } } },
    { seq: 5, kind: { type: "tool_call_completed", data: { call_id: "clean-read", ok: true, output: "read src/middleware/rateLimit.ts (18 lines)" } } },
    { seq: 6, kind: { type: "tool_call_requested", data: { turn_id: "tc", call_id: "clean-edit", tool: "edit_file", arguments: { path: "src/middleware/rateLimit.ts" } } } },
    { seq: 7, kind: { type: "tool_call_completed", data: { call_id: "clean-edit", ok: true, output: "+ 12 |   res.setHeader(\"Retry-After\", \"1\");" } } },
    { seq: 8, kind: { type: "assistant_message", data: { text: "Added `Retry-After` to the limiter; all 12 tests pass.", model: cleanModel } } },
  ];
  const longChatEvents = [{ seq: 1, kind: { type: "session_started", data: { cwd, model: "mock-provider/mock-model-fast", title: "Long scroll transcript" } } }];
  let longSeq = 2;
  for (let index = 1; index <= 18; index += 1) {
    longChatEvents.push({ seq: longSeq++, kind: { type: "user_message", data: { text: `Long transcript prompt ${index}` } } });
    longChatEvents.push({
      seq: longSeq++,
      kind: {
        type: "assistant_message",
        data: {
          text: `Long transcript reply ${index}. This paragraph deliberately spans enough lines to make the conversation scroll vertically across viewports.`,
          model: "mock-provider/mock-model-fast",
          usage: { input_tokens: 40 + index, output_tokens: 20 + index },
        },
      },
    });
  }
  const swarmEvents = [
    { seq: 1, kind: { type: "run_started", data: { goal: "Harden the approval path", cwd } } },
    { seq: 2, kind: { type: "agent_spawned", data: { agent_id: "a1", role: "orchestrator", model: "fcode/swarm", parent: null } } },
    { seq: 3, kind: { type: "agent_spawned", data: { agent_id: "a2", role: "planner", model: "mock-provider/mock-model-pro", parent: "a1" } } },
    { seq: 4, kind: { type: "agent_message", data: { from: "a1", to: "a2", text: "Plan the engine approval suspend/resume path." } } },
    { seq: 5, kind: { type: "agent_spawned", data: { agent_id: "a3", role: "critic", model: "mock-provider/mock-model-pro", parent: "a1" } } },
    { seq: 6, kind: { type: "agent_message", data: { from: "a2", to: "a3", text: "Plan: journal request, await decision, journal resolution." } } },
    { seq: 7, kind: { type: "agent_spawned", data: { agent_id: "a4", role: "coder-1", model: "mock-provider/mock-model-fast", parent: "a1", worktree: ".fcode/worktrees/approval" } } },
    { seq: 8, kind: { type: "agent_message", data: { from: "a3", to: "a4", text: "Request changes: prove deny never dispatches." } } },
    { seq: 9, kind: { type: "file_touched", data: { agent_id: "a4", path: "crates/fcode-core/src/engine.rs", locked: true } } },
    { seq: 10, kind: { type: "agent_state_changed", data: { agent_id: "a4", state: "running", detail: "cargo nextest approval" } } },
    { seq: 11, kind: { type: "critic_reviewed", data: { approved: true, notes: "bounded and truthful" } } },
    { seq: 12, kind: { type: "plan_proposed", data: { tasks: 4, text: "1. journal\n2. await\n3. resolve\n4. regression" } } },
  ];
  const swarm = {
    id: "019b0000-0000-7000-8000-0000000000bb",
    goal: scenario === "visuals" ? "Harden acme-api rate limiting" : "Harden the approval path",
    status: "running",
    agents: [
      { id: "a1", role: "orchestrator", state: "running", ok: true },
      { id: "a2", role: "planner", state: "completed", ok: true },
      { id: "a3", role: "critic", state: "completed", ok: true },
      { id: "a4", role: "coder-1", state: "running", ok: true },
    ],
    events: swarmEvents,
  };
  const pauseEvents = [
    { seq: 1, kind: { type: "session_started", data: { cwd, model: "mock-provider/mock-model-fast", title: "Paused long task" } } },
    { seq: 2, kind: { type: "user_message", data: { text: "Analyze the workspace and summarize findings." } } },
    { seq: 3, kind: { type: "assistant_message", data: { text: "Progress summary: inspected the workspace and saved the remaining steps.", model: "mock-provider/mock-model-fast", usage: { input_tokens: 640, output_tokens: 180 } } } },
    { seq: 4, kind: { type: "turn_paused", data: { turn_id: "tp1", reason: "max_steps_reached", step_limit: 64 } } },
  ];
  const errorFixture = scenario === "reportable-error"
    ? { code: "provider_response_parse", message: "invalid provider response: SSE data is not a valid chat chunk", details: "provider parse failure fixture" }
    : scenario === "auth-error"
      ? { code: "auth", message: "invalid api key: missing credential for provider `vultr` (HTTP 401)", details: "HTTP 401" }
      : scenario === "network-error"
        ? { code: "network", message: "provider DNS resolution failed: offline or timeout", details: "dns failure fixture" }
        : { code: "backend", message: "The provider is temporarily unavailable.", details: "provider unavailable fixture" };
  const errorEvents = [
    { seq: 1, kind: { type: "session_started", data: { cwd, model: "mock-provider/mock-model-fast", title: "Error card fixture" } } },
    { seq: 2, kind: { type: "user_message", data: { text: "Run the unavailable provider step." } } },
    { seq: 3, kind: { type: "error", data: { error: { ...errorFixture, retryable: true, details: { provider: "mock", detail: errorFixture.details } } } } },
  ];
  const longPromptToken = "long-turkish-prompt-fixture-token-".repeat(12);
  const longPromptEvents = [
    { seq: 1, kind: { type: "session_started", data: { cwd, model: "mock-provider/mock-model-fast", title: "Long prompt fixture" } } },
    {
      seq: 2,
      kind: {
        type: "user_message",
        data: {
          text: [
            "Uzun bir istem fixture'ı: satır sonu olmayan uzun bir belirteçle birlikte kısa bir Türkçe açıklama.",
            longPromptToken,
          ].join("\n"),
        },
      },
    },
    {
      seq: 3,
      kind: {
        type: "assistant_message",
        data: {
          text: [
            "Aşağıdaki uzun blok kartın dışına taşmamalı:",
            "",
            "```text",
            longPromptToken,
            "```",
          ].join("\n"),
          model: "mock-provider/mock-model-fast",
          usage: { input_tokens: 900, output_tokens: 240 },
        },
      },
    },
  ];
  const sessionEvents = scenario === "approval"
    ? [...chatEvents.slice(0, 3), approvalEvent]
    : scenario === "markdown"
      ? markdownEvents
      : scenario === "dogfooding"
        ? dogfoodingEvents
        : scenario === "longchat"
          ? longChatEvents
          : scenario === "pause"
            ? pauseEvents
            : scenario === "error" || scenario === "reportable-error" || scenario === "auth-error" || scenario === "network-error"
              ? errorEvents
              : scenario === "longprompt"
                ? longPromptEvents
                : scenario === "visuals"
                  ? acmeEvents
                  : scenario === "visuals-clean"
                    ? cleanEvents
                    : scenario === "chat" || scenario === "swarm" ? chatEvents : [];
  const runtimeEvents = new Map();
  const baseEventsFor = (sessionId) => {
    if (sessionId === sessions[0].id) return sessionEvents;
    return [];
  };
  const eventsFor = (sessionId) => [...baseEventsFor(sessionId), ...(runtimeEvents.get(sessionId) ?? [])];
  const pushRuntimeEvent = (sessionId, kind) => {
    const events = runtimeEvents.get(sessionId) ?? [];
    const seq = baseEventsFor(sessionId).length + events.length + 1;
    events.push({ seq, kind });
    runtimeEvents.set(sessionId, events);
  };
  const summary = {
    id: sessions[0].id,
    title: scenario === "markdown" ? "Markdown & tool groups" : scenario === "dogfooding" ? "Dogfooding tool groups" : scenario === "longchat" ? "Long scroll transcript" : scenario === "pause" ? "Paused long task" : scenario === "error" ? "Error card fixture" : scenario === "longprompt" ? "Long prompt fixture" : scenario === "visuals" ? "Add rate-limit middleware" : scenario === "visuals-clean" ? "Add Retry-After header" : scenario === "chat" || scenario === "approval" || scenario === "swarm" ? "Harden approvals" : "fcode",
    status: scenario === "approval" ? "awaiting_approval" : "idle",
    model: isCleanVisuals ? cleanModel : "mock-provider/mock-model-fast",
    cwd: rawWorkspaceCwd,
    event_count: sessionEvents.length + 1,
    last_seq: sessionEvents.at(-1)?.seq ?? 1,
  };
  const providerCatalog = [
    { id: "openai", name: "OpenAI", wire: "openai_responses", auth_kind: "api_key", env_var: "OPENAI_API_KEY", default_base_url: "https://api.openai.com/v1", popular: true, configured: false, models: ["gpt-5", "gpt-5-mini"], source: "preset" },
    { id: "anthropic", name: "Anthropic", wire: "anthropic_messages", auth_kind: "api_key", env_var: "ANTHROPIC_API_KEY", default_base_url: "https://api.anthropic.com", popular: true, configured: false, models: ["claude-sonnet-4-20250514"], source: "preset" },
    { id: "google", name: "Google Gemini", wire: "gemini_generate_content", auth_kind: "api_key", env_var: "GEMINI_API_KEY", default_base_url: "https://generativelanguage.googleapis.com/v1beta", popular: true, configured: false, models: ["gemini-2.5-pro", "gemini-2.5-flash"], source: "preset" },
    { id: "openrouter", name: "OpenRouter", wire: "openai_chat", auth_kind: "api_key", env_var: "OPENROUTER_API_KEY", default_base_url: "https://openrouter.ai/api/v1", popular: true, configured: false, models: ["openai/gpt-5"], source: "preset" },
    { id: "ollama", name: "Ollama (Local)", wire: "ollama_chat", auth_kind: "local_no_key", env_var: "", default_base_url: "http://127.0.0.1:11434/v1", popular: true, configured: false, models: ["qwen3:8b"], source: "preset" },
    // Like the real daemon, the catalog only serves known catalog providers;
    // custom providers from providers.toml never appear here.
    { id: "vultr", name: "Vultr", wire: "openai_chat", auth_kind: "api_key", env_var: "VULTR_API_KEY", default_base_url: "https://api.vultrinference.com/v1", popular: false, configured: true, models: [], source: "builtin", base_url: "https://api.vultrinference.com/v1", ready: true, keys: [] },
    { id: "google-vertex", name: "Google Vertex AI", tier: "popular", wire: "vertex", auth_mode: "adc", base_url: "https://aiplatform.googleapis.com", api_key_env: "", local: false, supported: true, models: [{ id: "gemini-4-neon", name: "Gemini 4 Neon", output: 65536, tool_call: true, reasoning: true }, { id: "gemini-4-hydrogen" }], all_models: [] },
    { id: "amazon-bedrock", name: "Amazon Bedrock", tier: "popular", wire: "bedrock", auth_mode: "cloud_iam", base_url: "", api_key_env: "AWS_ACCESS_KEY_ID", local: false, supported: false, unsupported_reason: "Bedrock wire dialect is not implemented in native Rust; use a Bedrock-compatible OpenAI gateway", models: [] },
  ];
  if (isCleanVisuals && !providerCatalog.some((entry) => entry.id === "demo")) {
    providerCatalog.unshift({
      id: "demo",
      name: "Demo",
      wire: "openai_chat",
      auth_kind: "api_key",
      env_var: "",
      default_base_url: "http://127.0.0.1:9/v1",
      popular: false,
      configured: true,
      models: ["local-model"],
      source: "custom",
      base_url: "http://127.0.0.1:9/v1",
      ready: true,
      keys: [],
    });
  }
  providerCatalog.forEach((entry) => {
    if (entry.supported === undefined) entry.supported = true;
    if (!entry.base_url) entry.base_url = entry.default_base_url || "";
    if (!entry.auth_mode) entry.auth_mode = entry.auth_kind || "api_key";
    if (!Array.isArray(entry.auth_modes)) entry.auth_modes = [entry.auth_mode];
    if (entry.api_key_env === undefined) entry.api_key_env = entry.env_var || "";
    if (!entry.tier) entry.tier = entry.popular ? "popular" : entry.id === "vultr" ? "cloud" : "local";
  });
  // Mirrors the real daemon's `provider_entry` payload (crates/fcode-daemon/
  // src/providers_api.rs): ids, wire, config and readiness only. No `name`,
  // `local` or `auth_mode`, so views must resolve those from catalog or
  // preset metadata like they do against the real daemon.
  const providerManageEntry = (id, source, overrides = {}) => ({
    id,
    source,
    base_url: "",
    wire: "openai",
    api_key_env: null,
    rotation: null,
    cooldown_base_secs: null,
    chat_models: [],
    image_models: [],
    enabled_models: [],
    disabled_models: [],
    default_model: null,
    ready: false,
    keys: [],
    ...overrides,
  });
  const providerManageList = [
    providerManageEntry("vultr", "builtin", { base_url: "https://api.vultrinference.com/v1", ready: true }),
    providerManageEntry("openai", "preset", { base_url: "https://api.openai.com/v1", wire: "openai_responses", api_key_env: "OPENAI_API_KEY", chat_models: ["gpt-5", "gpt-5-mini"] }),
    providerManageEntry("anthropic", "preset", { base_url: "https://api.anthropic.com", wire: "anthropic_messages", api_key_env: "ANTHROPIC_API_KEY", chat_models: ["claude-sonnet-4-20250514"] }),
    providerManageEntry("gemini", "preset", { base_url: "https://generativelanguage.googleapis.com/v1beta", wire: "gemini_native", api_key_env: "GEMINI_API_KEY", chat_models: ["gemini-2.5-pro", "gemini-2.5-flash"] }),
    providerManageEntry("openrouter", "preset", { base_url: "https://openrouter.ai/api/v1", wire: "openai_chat", api_key_env: "OPENROUTER_API_KEY", chat_models: ["openai/gpt-5"] }),
    providerManageEntry("google-vertex", "preset", { base_url: "https://aiplatform.googleapis.com", wire: "vertex" }),
    providerManageEntry("ollama", "preset", { base_url: "http://127.0.0.1:11434/v1", wire: "ollama", chat_models: ["qwen3:8b"] }),
    providerManageEntry("lmstudio", "preset", { base_url: "http://127.0.0.1:1234/v1", chat_models: [] }),
    providerManageEntry("mock-provider", "custom", {
      base_url: "http://127.0.0.1:9/v1",
      api_key_env: "FCODE_TEST_API_KEY",
      chat_models: ["mock-model-fast", "mock-model-pro"],
      ready: true,
      keys: [{ id: "key-1", name: "primary", enabled: true, priority: 0, weight: 1, has_api_key: true, api_key_env: null }],
    }),
  ];
  if (isCleanVisuals) {
    providerManageList.push(providerManageEntry("demo", "custom", { base_url: "http://127.0.0.1:9/v1", ready: true, chat_models: ["local-model"] }));
  }
  const memoryItems = [
    { id: "m1", layer: "semantic", content: "Existing semantic invariant" },
  ];
  const pluginsList = [
    {
      id: "builtin:swarm",
      name: "swarm",
      version: releaseVersion,
      enabled: true,
      builtin: true,
      description: "Built-in /swarm multi-agent coordinator skill",
      commands: ["swarm"],
    },
    {
      id: "focus-mode",
      name: "focus-mode",
      version: "0.2.0",
      enabled: true,
      builtin: false,
      scope: "user",
      description: "Keeps the sidebar collapsed while a task is running.",
      capabilities: ["process", "files"],
      commands: ["focus"],
      path: "/mock/.config/fcode/plugins/focus-mode/fcode-plugin.toml",
    },
  ];
  const skillsList = [
    {
      name: "swarm",
      description: "Run autonomous parallel specialist subagents on complex multi-file tasks.",
      builtin: true,
      scope: "builtin",
      command: "/swarm",
      enabled: true,
      path: "",
    },
    {
      name: "review-notes",
      description: "Structured code-review checklist with risk notes.",
      builtin: false,
      scope: "global",
      enabled: true,
      path: "/mock/.config/fcode/skills/review-notes/SKILL.md",
    },
    {
      name: "release-checklist",
      description: "Repository release verification checklist.",
      builtin: false,
      scope: "workspace",
      enabled: true,
      path: "/workspace/fcode/.fcode/skills/release-checklist/SKILL.md",
    },
  ];
  const extensionPaths = {
    skills_global: "/mock/.config/fcode/skills",
    skills_workspace: "/workspace/fcode/.fcode/skills",
    plugins_global: "/mock/.config/fcode/plugins",
    plugins_workspace: "/workspace/fcode/.fcode/plugins",
    mcp: "/mock/.local/share/fcode/mcp.json",
  };
  const workspaceFiles = [
    "Cargo.toml",
    "README.md",
    "justfile",
    "apps/desktop/src/components/shell-composer.ts",
    "apps/desktop/src/components/project-tree.ts",
    "crates/fcode-daemon/src/dispatcher.rs",
    "crates/fcode-core/src/engine/mod.rs",
    "crates/fcode-tui/src/app/mentions.rs",
    "docs/ARCHITECTURE.md",
    "website/index.md",
    "apps/desktop/src/components/shell-chrome.ts",
    "apps/desktop/src/components/shell-events.ts",
    "apps/desktop/src/components/context-menus.ts",
    "apps/desktop/src/components/updater-modal.ts",
    "apps/desktop/src/lib/mentions.ts",
    "apps/desktop/src/state/actions-session.ts",
    "apps/desktop/src/state/actions-workspace.ts",
    "apps/desktop/src/styles/sidebar.css",
    "apps/desktop/src/styles/composer.css",
    "apps/desktop/src/ui/floating.ts",
    "apps/desktop/src/ui/context-menu.ts",
    "apps/desktop/src/ui/picker.ts",
    "crates/fcode-daemon/src/api_extra.rs",
    "crates/fcode-daemon/src/http.rs",
    "crates/fcode-daemon/src/state.rs",
    "crates/fcode-daemon/src/updater.rs",
    "crates/fcode-tui/src/runner/keys.rs",
    "crates/fcode-tui/src/runner/mod.rs",
    "crates/fcode-brand/src/copy.rs",
    "shared/brand-copy.json",
  ];
  const fileContents = {
    "README.md": "# fcode\n\nNative Rust coding-agent harness.\n",
    "Cargo.toml": "[workspace]\nresolver = \"3\"\n",
    "apps/desktop/src/components/shell-composer.ts": "// composer mock content\nexport const mentionMock = true;\n",
  };
  const rawConfigs = {
    mcp: JSON.stringify({ mcpServers: {} }, null, 2),
    plugins: JSON.stringify({ disabled: [] }, null, 2),
    providers: "[providers.mock-provider]\nbase_url = \"http://127.0.0.1:9/v1\"\n",
  };
  const branchState = new Map();
  const branchSeed = (repo) => {
    const current = String(repo.branch || "main");
    const names = [current, "main", "feat/v1.0.4", "release/v1.0.2"].filter((name, index, list) => list.indexOf(name) === index);
    return {
      cwd: String(repo.path),
      current,
      dirty: Boolean(repo.dirty),
      branches: names.map((name) => ({ name, current: name === current, remote: false })),
    };
  };
  for (const repo of gitRepos.repos) branchState.set(String(repo.path), branchSeed(repo));
  const branchesFor = (cwdValue) => {
    const key = String(cwdValue || cwd);
    if (!branchState.has(key)) {
      const repo = gitRepos.repos[0] ?? rootRepo;
      branchState.set(key, branchSeed({ ...repo, path: key }));
    }
    return branchState.get(key);
  };
  const systemInfo = {
    version: releaseVersion,
    os: "linux",
    arch: "x86_64",
    target: "x86_64-unknown-linux-gnu",
    commit: "a1b2c3d",
    runtime: "Rust (release)",
    daemon: "fcode-daemon",
  };
  const visualVerticalPack = {
    plugin: "acme-release",
    scope: "workspace",
    id: "acme-release",
    display_name: "ACME Release",
    playful_name: null,
    tagline: "Release workbench for acme-api",
    accent_hex: "#E5484D",
    accent_ink_dark: "#FF6B70",
    accent_ink_light: "#C42B33",
    default_mode: "triage",
    system_prompt: "Neutral release workbench fixture for deterministic screenshots.",
    capabilities: ["process", "files"],
    modes: [{
      id: "triage",
      slash_command: "/triage",
      label: "Triage",
      description: "Triage release blockers for acme-api",
      permission_profile: "auto-edit",
      system_prompt_append: "",
      default_tools: [],
      required_capabilities: [],
    }],
    panels: [
      { id: "acme_release_status", title: "Release Status", slot: "inspector", kind: "status_ledger", source_command: "status_json", source_mcp_tool: null, refresh_on: "session_start", actions: [] },
      { id: "acme_release_badge", title: "Release Gate", slot: "topbar_badge", kind: "action_bar", source_command: null, source_mcp_tool: null, refresh_on: "manual", actions: [{ id: "run-checks", label: "Run checks", command: "/triage", args: [] }] },
      { id: "acme_release_details", title: "Release Details", slot: "sidebar", kind: "key_value", source_command: "details_json", source_mcp_tool: null, refresh_on: "session_start", actions: [] },
      { id: "acme_release_table", title: "Checks Matrix", slot: "workbench_tab", kind: "table", source_command: "checks_json", source_mcp_tool: null, refresh_on: "session_start", actions: [] },
    ],
    mcp_bridges: [],
  };
  const visualPanelData = {
    acme_release_status: {
      schema_version: 1,
      kind: "status_ledger",
      badge: { label: "Ready to ship", tone: "ok" },
      items: [
        { label: "Tests", value: "14 / 14 passing", tone: "ok" },
        { label: "Review threads", value: "0 open", tone: "ok" },
        { label: "Bundle delta", value: "-1.8 KB", tone: "accent" },
        { label: "Workspace locks", value: "1 held", tone: "neutral" },
      ],
    },
    acme_release_badge: { schema_version: 1, kind: "action_bar" },
    acme_release_details: {
      schema_version: 1,
      kind: "key_value",
      entries: [
        { key: "Version", value: releaseVersion },
        { key: "Branch", value: "main" },
        { key: "Owner", value: "Release crew" },
        { key: "Window", value: "17:40 UTC" },
      ],
    },
    acme_release_table: {
      schema_version: 1,
      kind: "table",
      columns: ["Check", "Scope", "Status"],
      rows: [
        ["Unit tests", "src/rateLimit.ts", "pass"],
        ["Typecheck", "acme-api", "pass"],
        ["Contract tests", "headers", "pass"],
        ["Package audit", "deps", "pass"],
      ],
    },
  };
  const visualNotes = scenario === "visuals"
    ? [
        {
          id: "019b0000-0000-7000-8000-0000000000a1",
          session_id: sessions[0].id,
          title: "Rate-limit middleware notes",
          body: "Token bucket capacity 60, refill 1/s.\nRetry-After derives from refillPerSecond.\nAdd stale-key eviction test before merge.",
          created_at: "2026-12-23T17:40:00Z",
        },
        {
          id: "019b0000-0000-7000-8000-0000000000a2",
          session_id: sessions[0].id,
          title: "Release checklist",
          body: "Run unit + contract checks, confirm transcript export, tag after review.",
          created_at: "2026-12-23T17:42:00Z",
        },
      ]
    : [];
  const responses = {
    "/api/v1/system/info": systemInfo,
    "/api/v1/commands": { commands: [{ name: "/focus", plugin: "focus-mode", description: "Focus the current workspace", args: [] }] },
    "/api/v1/mcp/runtime": {
      sessions: scenario === "mcp" || scenario === "visuals"
        ? [{
            session_id: sessions[0].id,
            servers: [{ name: "fcode-filesystem", transport: "stdio", trusted: true }],
            tools: [
              { name: "mcp__fcode-filesystem__read", server: "fcode-filesystem", tool: "read", description: "Read a file with LINE#HASH anchors", trusted: true },
              { name: "mcp__fcode-filesystem__edit", server: "fcode-filesystem", tool: "edit", description: "Apply anchored edits", trusted: true },
            ],
          }]
        : [],
    },
    "/api/v1/providers": {
      builtin: [{ id: "vultr", ready: true, builtin: true, source: "builtin" }],
      custom: [
        ...(isCleanVisuals ? [{ id: "demo", ready: true, builtin: false, source: "custom", base_url: "http://127.0.0.1:9/v1" }] : []),
        { id: "mock-provider", ready: true, builtin: false, source: "custom", base_url: "http://127.0.0.1:9/v1" },
      ],
      providers: providerCatalog,
    },
    "/api/v1/providers/manage": { providers: providerManageList },
    "/api/v1/providers/catalog": { providers: providerCatalog, total: providerCatalog.length },
    "/api/v1/models": { models: [
      ...(isCleanVisuals ? [{ route: cleanModel, capability: "chat", ready: true }] : []),
      { route: "mock-provider/mock-model-fast", capability: "chat", ready: true },
      { route: "mock-provider/mock-model-pro", capability: "chat", ready: true, context_window: 200000, vision: true, tools: true, reasoning: true },
      { route: "mock-provider/mock-model-very-long-identifier-with-context-window-plus-extra", capability: "chat", ready: true },
      { route: "mock-provider/mock-model-offline", capability: "chat", ready: false },
    ] },
    "/api/v1/presets": { presets: [] },
    "/api/v1/sessions": { sessions },
    "/api/v1/schedules": {
      jobs: scenario === "visuals"
        ? [
            { id: "acme-nightly-deps", title: "Nightly dependency audit", cron: "0 2 * * *", human_schedule: "Every night at 02:00", prompt: "Audit acme-api dependencies and open a summary issue for notable updates.", cwd, model: "mock-provider/mock-model-fast", enabled: true },
            { id: "acme-release-notes", title: "Release notes draft", cron: "0 16 * * 5", human_schedule: "Fridays at 16:00", prompt: "Draft release notes from merged acme-api pull requests and summarize checks.", cwd, model: "mock-provider/mock-model-fast", enabled: false },
          ]
        : [],
    },
    "/api/v1/memory": { items: [] },
    "/api/v1/extensions": {
      plugins: pluginsList,
      skills: skillsList,
      roots: extensionPaths,
      paths: extensionPaths,
      connectors: [{ name: "github", description: "Repository issues and pull requests", credential_env: "GITHUB_TOKEN" }],
    },
    "/api/v1/plugins": {
      plugins: pluginsList,
      skills: skillsList,
      paths: extensionPaths,
      commands: [{ name: "/focus", plugin: "focus-mode", description: "Focus workspace", args: [] }],
      tools: [{ name: "claude_skill_swarm", plugin: "swarm" }],
      mcp_bridges: [],
    },
    "/api/v1/swarms": { runs: scenario === "swarm" || scenario === "visuals" ? [{ id: swarm.id, goal: swarm.goal, status: swarm.status, agents: swarm.agents, event_count: swarm.events.length }] : [] },
    [`/api/v1/swarms/${swarm.id}`]: swarm,
    [`/api/v1/sessions/${sessions[0].id}`]: { session: { summary }, events: sessionEvents },
    [`/api/v1/sessions/${sessions[0].id}/events?after_seq=0&limit=200`]: { events: sessionEvents },
    [`/api/v1/sessions/${sessions[0].id}/permission`]: { mode: "ask" },
  };
  const invoke = async (command, args = {}) => {
    if (command === "daemon_health") return "ok";
    if (command === "workspace_info") return JSON.stringify({ cwd: rawWorkspaceCwd, branch: "main", daemon: "http://127.0.0.1:8899", version: scenario === "whatsnew" ? "1.0.7-rc.1" : releaseVersion });
    if (command === "set_workspace") return JSON.stringify({ cwd: args.path ?? cwd, branch: "main" });
    if (command === "daemon_get") {
      const path = String(args.path ?? "");
      const bare = path.split("?")[0] ?? path;
      if (bare === "/api/v1/settings") return JSON.stringify(settings);
      if (bare === "/api/v1/system/info") return JSON.stringify(systemInfo);
      if (bare === "/api/v1/git/repos") return JSON.stringify(gitRepos);
      if (bare === "/api/v1/git/branches") {
        const q = new URLSearchParams(path.split("?")[1] ?? "");
        return JSON.stringify(branchesFor(q.get("cwd") || cwd));
      }
      if (bare === "/api/v1/environments") return JSON.stringify({ environments });
      if (bare === "/api/v1/environments/active") {
        return JSON.stringify({
          id: activeEnvironmentId,
          environment: environments.find((item) => item.id === activeEnvironmentId) ?? null,
        });
      }
      if (bare === "/api/v1/environments/browse") {
        const q = new URLSearchParams(path.split("?")[1] ?? "");
        const envId = q.get("env") || activeEnvironmentId;
        const requested = q.get("path") || "/home/user";
        return JSON.stringify({
          env: envId,
          cwd: requested,
          parent: "/home",
          entries: [
            { name: "fcode", path: `${requested.replace(/\/$/, "")}/fcode`, kind: "dir" },
            { name: "websites", path: `${requested.replace(/\/$/, "")}/websites`, kind: "dir" },
          ],
        });
      }
      const eventsMatch = /^\/api\/v1\/sessions\/([^/]+)\/events$/.exec(bare);
      if (eventsMatch) {
        const sid = decodeURIComponent(eventsMatch[1] ?? "");
        const params = new URLSearchParams(path.split("?")[1] ?? "");
        const after = Number(params.get("after_seq") ?? 0);
        const limit = Math.max(1, Math.min(500, Number(params.get("limit") ?? 100)));
        const filtered = eventsFor(sid).filter((event) => Number(event.seq ?? 0) > after);
        const events = params.get("tail") === "true" ? filtered.slice(-limit) : filtered;
        return JSON.stringify({ events });
      }
      if (bare === "/api/v1/update/status") {
        let progress = window.__FCODE_MOCK_PROGRESS ?? null;
        if (scenario === "update-progress" && progress?.phase === "downloading") {
          const polls = Number(window.__FCODE_PROGRESS_POLLS ?? 0);
          window.__FCODE_PROGRESS_POLLS = polls + 1;
          if (polls >= 2) {
            const next = Math.min(100, Number(progress.percent ?? 0) + 30);
            progress = next >= 100
              ? {
                  phase: "ready_to_restart",
                  percent: 100,
                  path: "/mock/updates/fcode_1.5.0_x64-setup.exe",
                  latest_version: "v1.5.0",
                  current_version: "1.0.6",
                  channel: settings.update_channel,
                }
              : { ...progress, percent: next, channel: settings.update_channel };
            window.__FCODE_MOCK_PROGRESS = progress;
          }
        }
        return JSON.stringify({ ok: true, update: updateStatus(), progress });
      }
      if (bare === "/api/v1/telemetry/diagnostics") return JSON.stringify({ ok: true, diagnostics_enabled: settings.diagnostics_enabled });
      if (bare === "/api/v1/telemetry/summary") return JSON.stringify(telemetrySummary);
      if (bare === "/api/v1/mcp") return JSON.stringify({ servers: mcpServers });
      if (bare === "/api/v1/memory") {
        const q = (new URLSearchParams(path.split("?")[1] ?? "").get("q") ?? "").toLowerCase();
        const items = q ? memoryItems.filter((it) => it.content.toLowerCase().includes(q)) : memoryItems;
        return JSON.stringify({ items });
      }
      if (bare === "/api/v1/files") {
        const q = (new URLSearchParams(path.split("?")[1] ?? "").get("q") ?? "").trim().toLowerCase();
        const files = q ? workspaceFiles.filter((file) => file.toLowerCase().includes(q)) : workspaceFiles;
        return JSON.stringify({ files, total: workspaceFiles.length, truncated: false, environment_id: new URLSearchParams(path.split("?")[1] ?? "").get("environment_id") ?? "local" });
      }
      if (bare === "/api/v1/files/content") {
        const params = new URLSearchParams(path.split("?")[1] ?? "");
        const requested = params.get("path") ?? "";
        return JSON.stringify({
          path: requested,
          content: fileContents[requested] ?? `// mock content for ${requested}\n`,
          truncated: false,
        });
      }
      if (bare === "/api/v1/extensions") {
        return JSON.stringify({
          plugins: pluginsList,
          skills: skillsList,
          skill_roots: extensionPaths,
          paths: extensionPaths,
          files: workspaceFiles,
          connectors: [{ name: "github", description: "Repository issues and pull requests", credential_env: "GITHUB_TOKEN" }],
        });
      }
      if (bare === "/api/v1/skills") {
        return JSON.stringify({ skills: skillsList, roots: extensionPaths, paths: extensionPaths });
      }
      if (bare === "/api/v1/plugins") {
        return JSON.stringify({
          plugins: pluginsList,
          skills: skillsList,
          paths: extensionPaths,
          commands: [{ name: "/focus", plugin: "focus-mode", description: "Focus workspace", args: [] }],
          tools: [{ name: "claude_skill_swarm", plugin: "swarm" }],
          mcp_bridges: [],
        });
      }
      if (bare === "/api/v1/import/scan") return JSON.stringify(importScan);
      if (bare === "/api/v1/config/raw") {
        const kind = new URLSearchParams(path.split("?")[1] ?? "").get("kind") ?? "mcp";
        return JSON.stringify({ kind, format: kind === "providers" ? "toml" : "json", path: `/mock/.config/fcode/${kind}`, content: rawConfigs[kind] ?? "{}" });
      }
      if (bare === "/api/v1/verticals") {
        return JSON.stringify({
          schema_version: 1,
          vertical_packs: scenario === "visuals" ? [visualVerticalPack] : [],
          modes: [],
          panels: [],
        });
      }
      const verticalPanelMatch = /^\/api\/v1\/verticals\/([^/]+)\/panels\/([^/]+)$/.exec(bare);
      if (verticalPanelMatch) {
        const panelId = decodeURIComponent(verticalPanelMatch[2] ?? "");
        return JSON.stringify({
          ok: true,
          panel_id: panelId,
          data: scenario === "visuals" ? (visualPanelData[panelId] ?? null) : null,
        });
      }
      const sessionNotesMatch = /^\/api\/v1\/sessions\/([^/]+)\/notes$/.exec(bare);
      if (sessionNotesMatch) {
        const sid = decodeURIComponent(sessionNotesMatch[1] ?? "");
        const notes = visualNotes.filter((note) => note.session_id === sid);
        return JSON.stringify({ ok: true, session_id: sid, count: notes.length, notes });
      }
      const sessionVerticalMatch = /^\/api\/v1\/sessions\/([^/]+)\/vertical$/.exec(bare);
      if (sessionVerticalMatch) {
        const sid = decodeURIComponent(sessionVerticalMatch[1] ?? "");
        const active = scenario === "visuals";
        return JSON.stringify({
          ok: true,
          session_id: sid,
          vertical: active ? visualVerticalPack : null,
          mode: active ? visualVerticalPack.modes[0] : null,
          state: { vertical_id: active ? visualVerticalPack.id : null, mode_id: active ? "triage" : null },
          permission_mode: active ? "auto-edit" : "ask",
          mcp: { servers: [], tools: [] },
        });
      }
      const sessionMcpMatch = /^\/api\/v1\/sessions\/([^/]+)\/mcp$/.exec(bare);
      if (sessionMcpMatch) {
        if (scenario === "mcp" || scenario === "visuals") {
          return JSON.stringify({
            servers: [{
              name: "fcode-filesystem",
              transport: "stdio",
              trusted: true,
              tools: ["read", "edit"],
              namespaced_tools: ["mcp__fcode-filesystem__read", "mcp__fcode-filesystem__edit"],
            }],
            tool_count: 2,
          });
        }
        return JSON.stringify({ servers: [], tool_count: 0 });
      }
      const genericSessionMatch = /^\/api\/v1\/sessions\/([^/]+)$/.exec(bare);
      if (genericSessionMatch) {
        const sid = decodeURIComponent(genericSessionMatch[1] ?? "");
        const row = sid === sessions[0].id ? null : sessions.find((item) => item.id === sid);
        if (row) return JSON.stringify({ session: { summary: { ...row, event_count: 2, last_seq: row.last_seq ?? 2 } }, summary: row, events: eventsFor(sid) });
      }
      if (path.startsWith(`/api/v1/sessions/${createdSession.id}/events`)) return JSON.stringify({ events: [] });
      if (path.startsWith(`/api/v1/sessions/${createdSession.id}`)) return JSON.stringify({ session: { summary: { ...createdSession, event_count: 1 } }, events: [] });
      if (path.startsWith(`/api/v1/sessions/${sessions[0].id}/events`)) return JSON.stringify({ events: sessionEvents });
      if (path.startsWith(`/api/v1/sessions/${sessions[0].id}`)) return JSON.stringify({ summary, events: sessionEvents });
      return JSON.stringify(responses[bare] ?? responses[path] ?? {});
    }
    if (command === "daemon_patch") {
      const path = String(args.path ?? "");
      const bare = path.split("?")[0] ?? path;
      if (bare === "/api/v1/settings") {
        const patch = JSON.parse(String(args.body ?? "{}"));
        window.__FCODE_SETTINGS_PATCHES = window.__FCODE_SETTINGS_PATCHES ?? [];
        window.__FCODE_SETTINGS_PATCHES.push(patch);
        if (patch && typeof patch === "object") Object.assign(settings, patch);
        persistSettings();
        return JSON.stringify(settings);
      }
      return JSON.stringify({ ok: true });
    }
    if (command === "daemon_post") {
      const path = String(args.path ?? "");
      const bare = path.split("?")[0] ?? path;
      const body = (() => {
        try {
          return JSON.parse(String(args.body ?? "{}")) ?? {};
        } catch {
          return {};
        }
      })();
      if (bare === "/api/v1/workspaces/authorize") {
        return JSON.stringify({ ok: true });
      }
      if (bare === "/api/v1/providers/local/probe") {
        return JSON.stringify({
          ok: true,
          servers: [{
            id: "ollama",
            name: "Ollama",
            base_url: "http://127.0.0.1:11434/v1",
            wire: "ollama",
            local: true,
            detected: true,
            models: ["qwen3:8b", "llama3.3:70b"],
            description: "Zero-key local models with automatic discovery",
          }],
        });
      }
      if (bare === "/api/v1/providers/connect") {
        window.__lastConnectBody = JSON.parse(JSON.stringify(body));
        const pid = String(body.id || "mock-provider");
        const entry = providerCatalog.find((item) => item.id === pid) || { id: pid, name: pid, source: "custom", wire: body.wire || "openai_chat", base_url: body.base_url || "", ready: true, keys: [] };
        return JSON.stringify({
          ok: true,
          saved: true,
          provider: { ...entry, ready: true, source: entry.source || "custom" },
          test: { ok: true, skipped: false, status: 200, latency_ms: 18, models_count: 2, error: null },
          models: ["mock-model-fast", "mock-model-pro"],
        });
      }
      if (bare === "/api/v1/commands/run") {
        window.__lastCommandBody = JSON.parse(JSON.stringify(body));
        return JSON.stringify({ ok: true, command: String(body.command || ""), plugin: "focus-mode", output: "command ok" });
      }
      if (bare === "/api/v1/git/branches/switch") {
        const target = branchesFor(body.cwd || cwd);
        const branchName = String(body.branch || "").trim();
        if (!branchName) throw new Error("branch name must not be empty");
        if (!body.create && !target.branches.some((entry) => entry.name === branchName && !entry.remote)) {
          throw new Error(`local branch \`${branchName}\` does not exist`);
        }
        if (body.create && !target.branches.some((entry) => entry.name === branchName)) {
          target.branches.unshift({ name: branchName, current: false, remote: false });
        }
        target.current = branchName;
        target.branches = target.branches.map((entry) => ({ ...entry, current: entry.name === branchName }));
        const repo = gitRepos.repos.find((item) => String(item.path) === String(body.cwd || cwd));
        if (repo) {
          repo.branch = branchName;
          repo.dirty = target.dirty;
        }
        if (String(body.cwd || cwd) === String(cwd)) {
          // Keep workspace header and session metadata in sync.
          rootRepo.branch = branchName;
        }
        return JSON.stringify(target);
      }
      if (bare === "/api/v1/sessions") {
        sessionPosts.push(body);
        return JSON.stringify({ session: createdSession });
      }
      const branchMatch = /^\/api\/v1\/sessions\/([^/]+)\/branch$/.exec(bare);
      if (branchMatch) {
        const sid = decodeURIComponent(branchMatch[1] ?? "");
        const source = sessions.find((item) => item.id === sid) ?? sessions[0];
        const nextId = `019b0000-0000-7000-8000-${String(900 + sessions.length).padStart(12, "0")}`;
        const branched = {
          id: nextId,
          title: String(body.title ?? `${source.title} · branch`),
          status: "idle",
          model: source.model,
          last_seq: 2,
          cwd,
          updated_at: new Date().toISOString(),
          parent_id: sid,
        };
        sessions.push(branched);
        pushRuntimeEvent(nextId, { type: "session_started", data: { cwd, model: source.model, title: branched.title } });
        pushRuntimeEvent(nextId, { type: "session_branched", data: { parent: sid } });
        return JSON.stringify({ session: branched });
      }
      const renameMatch = /^\/api\/v1\/sessions\/([^/]+)\/rename$/.exec(bare);
      if (renameMatch) {
        const sid = decodeURIComponent(renameMatch[1] ?? "");
        const title = String(body.title ?? "").trim();
        if (!title) throw new Error("title must not be empty");
        for (const item of sessions) {
          if (item.id === sid) item.title = title;
        }
        if (createdSession.id === sid) createdSession.title = title;
        if (summary.id === sid) summary.title = title;
        pushRuntimeEvent(sid, { type: "session_renamed", data: { title } });
        return JSON.stringify({ session: { id: sid, title } });
      }
      if (bare === "/api/v1/skills") {
        const name = String(body.name ?? "").trim().toLowerCase();
        const description = String(body.description ?? "").trim();
        const scope = String(body.scope ?? "workspace");
        if (!name || skillsList.some((skill) => skill.name === name)) throw new Error("skill already exists or invalid");
        skillsList.push({
          name,
          description,
          builtin: false,
          scope,
          enabled: true,
          path: scope === "global" ? `/mock/.config/fcode/skills/${name}/SKILL.md` : `/workspace/fcode/.fcode/skills/${name}/SKILL.md`,
        });
        return JSON.stringify({ ok: true, skills: skillsList, paths: extensionPaths });
      }
      const skillToggleMatch = /^\/api\/v1\/skills\/([^/]+)\/toggle$/.exec(bare);
      if (skillToggleMatch) {
        const name = decodeURIComponent(skillToggleMatch[1] ?? "");
        const skill = skillsList.find((item) => item.name === name);
        if (!skill) throw new Error("unknown skill");
        skill.enabled = Boolean(body.enabled);
        return JSON.stringify({ ok: true, name, enabled: skill.enabled, skills: skillsList, paths: extensionPaths });
      }
      if (bare.endsWith("/approvals")) {
        return JSON.stringify({ ok: true, approval_id: body.approval_id ?? null, decision: body.decision ?? null });
      }
      if (/^\/api\/v1\/sessions\/[^/]+\/cancel$/.test(bare)) {
        return JSON.stringify({ cancelled: true });
      }
      if (bare.includes("/prompt")) {
        const promptMatch = /^\/api\/v1\/sessions\/([^/]+)\/prompt$/.exec(bare);
        const sid = promptMatch ? decodeURIComponent(promptMatch[1] ?? "") : sessions[0].id;
        const promptText = String(body.text ?? "");
        window.__FCODE_PROMPT_POSTS.push({ sessionId: sid, text: promptText, body: JSON.parse(JSON.stringify(body)) });
        if (scenario === "slow") await new Promise((resolve) => setTimeout(resolve, 5000));
        if (scenario === "prompt-error") {
          pushRuntimeEvent(sid, { type: "user_message", data: { text: promptText } });
          pushRuntimeEvent(sid, {
            type: "error",
            data: { error: { code: "backend", message: "The provider is temporarily unavailable.", retryable: true, details: { provider: "mock" } } },
          });
          throw new Error(JSON.stringify({ code: "backend", message: "The provider is temporarily unavailable.", retryable: true }));
        }
        pushRuntimeEvent(sid, { type: "user_message", data: { text: promptText } });
        pushRuntimeEvent(sid, {
          type: "assistant_message",
          data: { text: "done", model: "mock-provider/mock-model-fast", usage: { input_tokens: 10, output_tokens: 5 } },
        });
        if (scenario === "approval") return JSON.stringify({ turnId: "t2", stop: "completed", assistantText: "approved" });
        return JSON.stringify({ turnId: "t1", stop: "completed", assistantText: "done" });
      }
      if (bare === "/api/v1/environments/active") {
        activeEnvironmentId = String(body.id ?? body.environment_id ?? body.env ?? "local");
        return JSON.stringify({
          id: activeEnvironmentId,
          environment: environments.find((item) => item.id === activeEnvironmentId) ?? null,
        });
      }
      if (/^\/api\/v1\/sessions\/[^/]+\/environment$/.test(bare)) {
        const envId = String(body.environment_id ?? body.id ?? body.env ?? "local");
        return JSON.stringify({ ok: true, environment_id: envId });
      }
      if (bare === "/api/v1/update/apply") {
        window.__FCODE_UPDATE_APPLIES = Number(window.__FCODE_UPDATE_APPLIES ?? 0) + 1;
        const stagedPath = "/mock/updates/fcode_1.5.0_x64-setup.exe";
        if (scenario === "update-progress") {
          window.__FCODE_MOCK_PROGRESS = { phase: "ready_to_restart", percent: 100, path: stagedPath, latest_version: "v1.5.0", current_version: "1.0.6", channel: settings.update_channel };
        }
        return JSON.stringify({ ok: true, path: stagedPath, message: "update downloaded · sha256 verified", progress: window.__FCODE_MOCK_PROGRESS ?? null });
      }
      if (bare === "/api/v1/telemetry/diagnostics") {
        if (typeof body.diagnostics_enabled === "boolean") {
          settings.diagnostics_enabled = body.diagnostics_enabled;
          persistSettings();
        }
        return JSON.stringify({ ok: true, diagnostics_enabled: settings.diagnostics_enabled });
      }
      if (bare === "/api/v1/telemetry/bug-report") {
        return JSON.stringify(bugReport(body.title, body.notes));
      }
      if (bare === "/api/v1/import/preview") {
        return JSON.stringify(importPreview(body.sources));
      }
      if (bare === "/api/v1/import/apply") {
        window.__FCODE_IMPORT_APPLY_BODIES.push(body);
        if (body.confirm !== true) throw new Error("import apply requires confirm: true");
        return JSON.stringify({ ok: true, providers_added: 1, providers_updated: 0, mcp_servers_added: 1, default_model_set: true, warnings: [] });
      }
      if (bare === "/api/v1/plugins/create") {
        const pname = String(body.name ?? "custom-plugin");
        pluginsList.push({ id: pname, name: pname, version: "0.1.0", enabled: true, builtin: false, description: `Template: ${body.template ?? "statusline"}`, commands: [] });
        return JSON.stringify({ ok: true, name: pname });
      }
      const pluginMatch = /^\/api\/v1\/plugins\/([^/]+)\/(enable|disable)$/.exec(bare);
      if (pluginMatch) {
        const pname = decodeURIComponent(pluginMatch[1] ?? "");
        const enable = pluginMatch[2] === "enable";
        const found = pluginsList.find((p) => p.name === pname);
        if (found) found.enabled = enable;
        return JSON.stringify({ ok: true, name: pname, enabled: enable });
      }
      if (bare === "/api/v1/memory") {
        memoryItems.push({ id: `m-${memoryItems.length + 1}`, layer: String(body.layer ?? "semantic"), content: String(body.content ?? "") });
        return JSON.stringify({ ok: true });
      }
      const mcpToggle = /^\/api\/v1\/mcp\/([^/]+)\/toggle$/.exec(bare);
      if (mcpToggle) {
        const name = decodeURIComponent(mcpToggle[1] ?? "");
        const server = mcpServers.find((item) => item.name === name || item.id === name);
        if (!server) return JSON.stringify({ ok: false, error: "unknown MCP server" });
        server.enabled = !server.enabled;
        return JSON.stringify({ ok: true, server });
      }
      if (bare === "/api/v1/config/raw") {
        const kind = String(body.kind ?? "mcp");
        rawConfigs[kind] = String(body.content ?? "{}");
        return JSON.stringify({ ok: true, kind });
      }
      if (bare === "/api/v1/mcp") {
        const server = { name: body.name, id: body.name, transport: body.transport ?? "stdio", command: body.command, url: body.url, enabled: true };
        mcpServers.push(server);
        return JSON.stringify({ ok: true, server });
      }
      if (bare === "/api/v1/providers/custom") {
        const id = String(body.id ?? "custom");
        providerCatalog.push({ id, name: id, wire: body.wire ?? "openai_chat", auth_kind: "api_key", popular: false, configured: true, models: body.chat_models ?? [] });
        return JSON.stringify({ ok: true, id });
      }
      return JSON.stringify({ ok: true, pending: 0 });
    }
    if (command === "daemon_delete") {
      const path = String(args.path ?? "");
      const providerMatch = /^\/api\/v1\/providers\/([^/]+)$/.exec(path);
      if (providerMatch) {
        const id = decodeURIComponent(providerMatch[1] ?? "");
        const entry = providerCatalog.find((item) => item.id === id);
        const managed = providerManageList.find((item) => item.id === id);
        const builtin = entry?.source === "builtin" || managed?.source === "builtin";
        if ((!entry && !managed) || builtin) return JSON.stringify({ ok: false, error: "provider cannot be deleted" });
        if (entry) providerCatalog.splice(providerCatalog.indexOf(entry), 1);
        if (managed) providerManageList.splice(providerManageList.indexOf(managed), 1);
        return JSON.stringify({ ok: true, id });
      }
      const memoryMatch = /^\/api\/v1\/memory\/([^/]+)$/.exec(path);
      if (memoryMatch) {
        const id = decodeURIComponent(memoryMatch[1] ?? "");
        const index = memoryItems.findIndex((item) => item.id === id);
        if (index >= 0) memoryItems.splice(index, 1);
        return JSON.stringify({ deleted: true });
      }
      const sessionDelete = /^\/api\/v1\/sessions\/([^/]+)$/.exec(path);
      if (sessionDelete) {
        const sid = decodeURIComponent(sessionDelete[1] ?? "");
        const index = sessions.findIndex((item) => item.id === sid);
        if (index >= 0) sessions.splice(index, 1);
        return JSON.stringify({ deleted: true, id: sid });
      }
      return JSON.stringify({ ok: true });
    }
    if (command === "open_project_folder" || command === "open_project_terminal") return String(args.path ?? "");
    if (command === "open_external_url") {
      window.__FCODE_OPENED_URLS = window.__FCODE_OPENED_URLS ?? [];
      window.__FCODE_OPENED_URLS.push(String(args.url ?? ""));
      return String(args.url ?? "");
    }
    if (command === "clone_repo") return `${String(args.parent ?? "/workspace")}/${String(args.name ?? "repo")}`;
    if (command === "create_worktree_at") return String(args.path ?? "/workspace/fcode-wt");
    if (command === "open_config_path") return `/mock/${args.kind}`;
    if (command === "spawn_shell" || command === "write_shell") return null;
    if (command === "get_restore_state") return localStorage.getItem("fcode-mock-restore") ?? "{}";
    if (command === "acknowledge_update_launch") {
      try {
        const restore = JSON.parse(localStorage.getItem("fcode-mock-restore") ?? "{}");
        delete restore.just_updated_from;
        localStorage.setItem("fcode-mock-restore", JSON.stringify(restore));
      } catch {
        localStorage.removeItem("fcode-mock-restore");
      }
      return null;
    }
    if (command === "window_context") return "{}";
    if (command === "open_new_window") {
      window.__FCODE_NEW_WINDOWS = Number(window.__FCODE_NEW_WINDOWS ?? 0) + 1;
      window.__FCODE_LAST_NEW_WINDOW = { cwd: args.cwd ?? null, session_id: args.sessionId ?? null };
      return "window-1";
    }
    if (command === "apply_update_and_restart") {
      window.__FCODE_UPDATE_RESTARTS = Number(window.__FCODE_UPDATE_RESTARTS ?? 0) + 1;
      window.__FCODE_UPDATE_RESTART_PAYLOAD = (() => {
        try { return JSON.parse(String(args.restoreJson ?? "{}")); } catch { return {}; }
      })();
      return JSON.stringify({ ok: true, restarted: true, mode: "mock", path: String(args.path ?? "") });
    }
    if (command === "daemon_log_tail") {
      if (scenario !== "visuals-clean") return "";
      return [
        "17:46:35 INFO daemon starting profile=stable",
        "17:46:35 INFO listening on 127.0.0.1:8899",
        "17:46:36 INFO mcp fcode-filesystem ready",
        "17:46:36 INFO workspace /workspace/acme-api",
        "17:46:37 INFO edit_file rateLimit.ts applied",
        "17:46:38 INFO test run 14 passed 0 failed",
      ].join("\n");
    }
    if (command === "list_files") return JSON.stringify(["apps/desktop/src/main.ts", "crates/fcode-core/src/engine.rs", "docs/BENCHMARKS.md"]);
    if (command === "tray_take_pending_session") return null;
    if (command === "tray_ack_pending_session") return null;
    if (command === "plugin:event|listen") return 0;
    if (command === "plugin:event|unlisten") return null;
    return JSON.stringify({});
  };
  window.__fcodeMock = {
    pushEvent(sessionId, kind) {
      pushRuntimeEvent(sessionId, kind);
    },
    eventsFor(sessionId) {
      return eventsFor(sessionId);
    },
  };
  window.__TAURI_INTERNALS__ = {
    invoke,
    transformCallback(callback) {
      const id = Math.floor(Math.random() * 1e9);
      window[`_${id}`] = callback;
      return id;
    },
    convertFileSrc: (value) => value,
    metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
  };
}
