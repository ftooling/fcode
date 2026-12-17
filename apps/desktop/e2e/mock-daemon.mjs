// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Browser-side deterministic daemon mock for Playwright geometry and visual
// tests. The real WebView2 suite talks to the live Rust daemon instead.

export function mockDaemon() {
  const params = new URLSearchParams(location.search);
  const scenario = params.get("scenario") ?? "welcome";
  const cwd = "/workspace/fcode";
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
    update_check_enabled: true,
    telemetry_enabled: false,
    theme: "dark",
    locale: "en",
    formal_mascot: false,
    swarm_auto_routing: true,
    telemetry_otlp_endpoint: "",
  };
  if (typeof persisted.theme === "string") settings.theme = persisted.theme;
  if (persisted.locale === "en" || persisted.locale === "tr") settings.locale = persisted.locale;
  if (typeof persisted.diagnostics_enabled === "boolean") settings.diagnostics_enabled = persisted.diagnostics_enabled;
  if (typeof persisted.update_check_enabled === "boolean") settings.update_check_enabled = persisted.update_check_enabled;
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
    name: "fcode",
    path: "/workspace/fcode",
    relative_path: "fcode",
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

  const environments = [
    { id: "local", name: "Local", detail: "This Computer", kind: "local", source: "local" },
    { id: "wsl:Ubuntu-24.04", name: "wsl:Ubuntu-24.04", kind: "wsl", distro: "Ubuntu-24.04", source: "wsl" },
    { id: "ssh:prod-eu", name: "ssh:prod-eu", kind: "ssh", host: "198.51.100.10", user: "deploy", source: "ssh" },
  ];

  const updateStatus = () => ({
    update_available: scenario === "update",
    latest_version: scenario === "update" ? "v1.5.0" : "v1.0.0",
    current_version: "1.0.0",
    status: scenario === "update" ? "update_available" : "up_to_date",
    notes_summary: scenario === "update"
      ? "v1.5.0 · faster artifact previews, richer multi-repo discovery, and safer approvals."
      : "fcode v1.0.0 is the current release.",
    release_url: scenario === "update" ? "https://github.com/ftooling/fcode/releases/tag/v1.5.0" : null,
    asset_name: scenario === "update" ? "fcode_1.5.0_x64-setup.exe" : null,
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

  const bugReport = (title) => {
    const safeTitle = String(title || "Bug report: fcode v1.0.0");
    const markdown = [
      `# ${safeTitle}`,
      "",
      "## Environment",
      "- Version: 1.0.0",
      "- Workspace: /home/<USER>/workspace/fcode",
      "- Runtime: desktop mock",
      "",
      "## Notes",
      "Diagnostics are scrubbed before this preview is produced.",
    ].join("\n");
    return {
      ok: true,
      title: safeTitle,
      markdown,
      github_url: `https://github.com/ftooling/fcode/issues/new?title=${encodeURIComponent(safeTitle)}&body=${encodeURIComponent(markdown)}`,
    };
  };

  const sessions = [
    { id: "019b0000-0000-7000-8000-000000000001", title: "fcode", status: "idle", model: "mock-provider/mock-model-fast", last_seq: 9, cwd, updated_at: new Date(now - 120000).toISOString() },
    { id: "019b0000-0000-7000-8000-000000000002", title: "terminal grid audit", status: "active", model: "mock-provider/mock-model-pro", last_seq: 4, cwd, updated_at: new Date(now - 3600000).toISOString() },
    { id: "019b0000-0000-7000-8000-000000000003", title: "swarm · provider docs", status: "completed", model: "mock-provider/mock-model-pro", last_seq: 22, cwd, updated_at: new Date(now - 86400000).toISOString() },
  ];
  const createdSession = {
    id: "019b0000-0000-7000-8000-000000000004",
    title: "fcode",
    status: "idle",
    model: "mock-provider/mock-model-fast",
    cwd,
    last_seq: 1,
  };
  // Lazy-session evidence: the array records every POST /api/v1/sessions.
  const sessionPosts = [];
  window.__FCODE_SESSION_POSTS = sessionPosts;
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
    "## v1.4.0 verification matrix",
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
    { seq: 2, kind: { type: "user_message", data: { text: "Render the v1.4.0 matrix and inspect twelve files." } } },
    { seq: 3, kind: { type: "assistant_message", data: { text: markdownText, reasoning: "Tables, fenced artifacts, and read-only calls are folded separately.", model: "mock-provider/mock-model-fast", usage: { input_tokens: 900, output_tokens: 420 } } } },
  ];
  let markdownSeq = 4;
  for (let index = 1; index <= 12; index += 1) {
    const callId = `read-${index}`;
    const file = `crates/fcode-core/src/file-${String(index).padStart(2, "0")}.rs`;
    markdownEvents.push({ seq: markdownSeq++, kind: { type: "tool_call_requested", data: { turn_id: "tm", call_id: callId, tool: "read_file", arguments: { path: file } } } });
    markdownEvents.push({ seq: markdownSeq++, kind: { type: "tool_call_completed", data: { call_id: callId, ok: true, output: `read ${file} (${index * 10} lines)` } } });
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
    goal: "Harden the approval path",
    status: "running",
    agents: [
      { id: "a1", role: "orchestrator", state: "running", ok: true },
      { id: "a2", role: "planner", state: "completed", ok: true },
      { id: "a3", role: "critic", state: "completed", ok: true },
      { id: "a4", role: "coder-1", state: "running", ok: true },
    ],
    events: swarmEvents,
  };
  const sessionEvents = scenario === "approval"
    ? [...chatEvents.slice(0, 3), approvalEvent]
    : scenario === "markdown"
      ? markdownEvents
      : scenario === "chat" || scenario === "swarm" ? chatEvents : [];
  const summary = {
    id: sessions[0].id,
    title: scenario === "markdown" ? "Markdown & tool groups" : scenario === "chat" || scenario === "approval" || scenario === "swarm" ? "Harden approvals" : "fcode",
    status: scenario === "approval" ? "awaiting_approval" : "idle",
    model: "mock-provider/mock-model-fast",
    cwd,
    event_count: sessionEvents.length + 1,
    last_seq: sessionEvents.at(-1)?.seq ?? 1,
  };
  const providerCatalog = [
    { id: "openai", name: "OpenAI", wire: "openai_responses", auth_kind: "api_key", env_var: "OPENAI_API_KEY", default_base_url: "https://api.openai.com/v1", popular: true, configured: false, models: ["gpt-5", "gpt-5-mini"] },
    { id: "anthropic", name: "Anthropic", wire: "anthropic_messages", auth_kind: "api_key", env_var: "ANTHROPIC_API_KEY", default_base_url: "https://api.anthropic.com", popular: true, configured: false, models: ["claude-sonnet-4-20250514"] },
    { id: "google", name: "Google Gemini", wire: "gemini_generate_content", auth_kind: "api_key", env_var: "GEMINI_API_KEY", default_base_url: "https://generativelanguage.googleapis.com/v1beta", popular: true, configured: false, models: ["gemini-2.5-pro", "gemini-2.5-flash"] },
    { id: "openrouter", name: "OpenRouter", wire: "openai_chat", auth_kind: "api_key", env_var: "OPENROUTER_API_KEY", default_base_url: "https://openrouter.ai/api/v1", popular: true, configured: false, models: ["openai/gpt-5"] },
    { id: "ollama", name: "Ollama (Local)", wire: "ollama_chat", auth_kind: "local_no_key", env_var: "", default_base_url: "http://127.0.0.1:11434/v1", popular: true, configured: false, models: ["qwen3:8b"] },
    { id: "mock-provider", name: "Mock Provider", wire: "openai_chat", auth_kind: "api_key", env_var: "FCODE_TEST_API_KEY", default_base_url: "http://127.0.0.1:9/v1", popular: true, configured: true, models: ["mock-model-fast", "mock-model-pro"] },
  ];
  const memoryItems = [
    { id: "m1", layer: "semantic", content: "Existing semantic invariant" },
  ];
  const pluginsList = [
    {
      id: "builtin:swarm",
      name: "swarm",
      version: "1.0.0",
      enabled: true,
      builtin: true,
      description: "Built-in /swarm multi-agent coordinator skill",
      commands: ["swarm"],
    },
  ];
  const rawConfigs = {
    mcp: JSON.stringify({ mcpServers: {} }, null, 2),
    plugins: JSON.stringify({ disabled: [] }, null, 2),
    providers: "[providers.mock-provider]\nbase_url = \"http://127.0.0.1:9/v1\"\n",
  };
  const responses = {
    "/api/v1/providers": { builtin: [{ id: "mock-provider", ready: true, builtin: false }], providers: providerCatalog },
    "/api/v1/providers/manage": { providers: providerCatalog },
    "/api/v1/providers/catalog": { providers: providerCatalog, total: providerCatalog.length },
    "/api/v1/models": { models: [
      { route: "mock-provider/mock-model-fast", capability: "chat", ready: true },
      { route: "mock-provider/mock-model-pro", capability: "chat", ready: true },
      { route: "mock-provider/mock-model-very-long-identifier-with-context-window-plus-extra", capability: "chat", ready: true },
    ] },
    "/api/v1/presets": { presets: [] },
    "/api/v1/sessions": { sessions },
    "/api/v1/schedules": { jobs: [] },
    "/api/v1/memory": { items: [] },
    "/api/v1/extensions": {
      plugins: [{ id: "builtin:swarm", name: "swarm", version: "1.0.0", enabled: true, builtin: true, description: "Built-in /swarm multi-agent coordinator skill", commands: ["swarm"] }],
      skills: [{ name: "swarm", description: "Parallel subagent orchestration (/swarm)", builtin: true, path: "builtin://swarm" }],
      connectors: [{ name: "github", description: "Repository issues and pull requests", credential_env: "GITHUB_TOKEN" }],
    },
    "/api/v1/plugins": {
      plugins: [{ id: "builtin:swarm", name: "swarm", version: "1.0.0", enabled: true, builtin: true, description: "Built-in /swarm multi-agent coordinator skill", commands: ["swarm"] }],
      skills: [{ name: "swarm", description: "Parallel subagent orchestration (/swarm)", builtin: true, path: "builtin://swarm" }],
    },
    "/api/v1/swarms": { runs: scenario === "swarm" ? [{ id: swarm.id, goal: swarm.goal, status: swarm.status, agents: swarm.agents, event_count: swarm.events.length }] : [] },
    [`/api/v1/swarms/${swarm.id}`]: swarm,
    [`/api/v1/sessions/${sessions[0].id}`]: { session: { summary }, events: sessionEvents },
    [`/api/v1/sessions/${sessions[0].id}/events?after_seq=0&limit=200`]: { events: sessionEvents },
    [`/api/v1/sessions/${sessions[0].id}/permission`]: { mode: "ask" },
  };
  const invoke = async (command, args = {}) => {
    if (command === "daemon_health") return "ok";
    if (command === "workspace_info") return JSON.stringify({ cwd, branch: "main", daemon: "http://127.0.0.1:8899", version: "1.0.0" });
    if (command === "set_workspace") return JSON.stringify({ cwd: args.path ?? cwd, branch: "main" });
    if (command === "daemon_get") {
      const path = String(args.path ?? "");
      const bare = path.split("?")[0] ?? path;
      if (bare === "/api/v1/settings") return JSON.stringify(settings);
      if (bare === "/api/v1/git/repos") return JSON.stringify(gitRepos);
      if (bare === "/api/v1/environments") return JSON.stringify({ environments });
      if (bare === "/api/v1/update/status") return JSON.stringify(updateStatus());
      if (bare === "/api/v1/telemetry/diagnostics") return JSON.stringify({ ok: true, diagnostics_enabled: settings.diagnostics_enabled });
      if (bare === "/api/v1/telemetry/summary") return JSON.stringify(telemetrySummary);
      if (bare === "/api/v1/mcp") return JSON.stringify({ servers: mcpServers });
      if (bare === "/api/v1/memory") {
        const q = (new URLSearchParams(path.split("?")[1] ?? "").get("q") ?? "").toLowerCase();
        const items = q ? memoryItems.filter((it) => it.content.toLowerCase().includes(q)) : memoryItems;
        return JSON.stringify({ items });
      }
      if (bare === "/api/v1/extensions") {
        return JSON.stringify({
          plugins: pluginsList,
          skills: [{ name: "swarm", description: "Parallel subagent orchestration (/swarm)", builtin: true, path: "builtin://swarm" }],
          connectors: [{ name: "github", description: "Repository issues and pull requests", credential_env: "GITHUB_TOKEN" }],
        });
      }
      if (bare === "/api/v1/plugins") {
        return JSON.stringify({
          plugins: pluginsList,
          skills: [{ name: "swarm", description: "Parallel subagent orchestration (/swarm)", builtin: true, path: "builtin://swarm" }],
        });
      }
      if (bare === "/api/v1/import/scan") return JSON.stringify(importScan);
      if (bare === "/api/v1/config/raw") {
        const kind = new URLSearchParams(path.split("?")[1] ?? "").get("kind") ?? "mcp";
        return JSON.stringify({ kind, format: kind === "providers" ? "toml" : "json", path: `/mock/.config/fcode/${kind}`, content: rawConfigs[kind] ?? "{}" });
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
      if (bare === "/api/v1/sessions") {
        sessionPosts.push(body);
        return JSON.stringify({ session: createdSession });
      }
      if (bare.endsWith("/approvals")) {
        return JSON.stringify({ ok: true, approval_id: body.approval_id ?? null, decision: body.decision ?? null });
      }
      if (bare.includes("/prompt")) {
        if (scenario === "slow") await new Promise((resolve) => setTimeout(resolve, 2500));
        if (scenario === "approval") return JSON.stringify({ turnId: "t2", stop: "completed", assistantText: "approved" });
        return JSON.stringify({ turnId: "t1", stop: "completed", assistantText: "done" });
      }
      if (bare === "/api/v1/update/apply") {
        window.__FCODE_UPDATE_APPLIES = Number(window.__FCODE_UPDATE_APPLIES ?? 0) + 1;
        return JSON.stringify({ ok: true, message: "update downloaded · sha256 verified" });
      }
      if (bare === "/api/v1/telemetry/diagnostics") {
        if (typeof body.diagnostics_enabled === "boolean") {
          settings.diagnostics_enabled = body.diagnostics_enabled;
          persistSettings();
        }
        return JSON.stringify({ ok: true, diagnostics_enabled: settings.diagnostics_enabled });
      }
      if (bare === "/api/v1/telemetry/bug-report") {
        return JSON.stringify(bugReport(body.title));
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
    if (command === "daemon_delete") return JSON.stringify({ ok: true });
    if (command === "spawn_shell" || command === "write_shell") return null;
    if (command === "daemon_log_tail") return "";
    if (command === "list_files") return JSON.stringify(["apps/desktop/src/main.ts", "crates/fcode-core/src/engine.rs", "docs/BENCHMARKS.md"]);
    if (command === "plugin:event|listen") return 0;
    if (command === "plugin:event|unlisten") return null;
    return JSON.stringify({});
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
