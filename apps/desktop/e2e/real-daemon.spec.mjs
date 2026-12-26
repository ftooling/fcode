// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// FULL-STACK, REAL-DAEMON E2E SUITE
// ----------------------------------
// This suite does NOT use mock-daemon.mjs. It spawns the actual
// `target/debug/fcode-daemon` binary, an OpenAI-compatible upstream stub, and a
// same-origin HTTP server that serves `dist/` while reverse-proxying
// `/healthz` and `/api/*` straight to the real daemon (exactly like production).
// All provider secrets are stripped from the daemon environment so every test
// is 100% offline and deterministic.
import { test, expect } from "playwright/test";
import { createServer } from "node:http";
import { spawn, execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import os from "node:os";

const REPO_ROOT = path.resolve(process.cwd(), "../..");
const DIST_DIR = path.resolve(process.cwd(), "dist");
const DAEMON_BIN = path.join(REPO_ROOT, "target/debug/fcode-daemon");

// Populated in beforeAll and shared by every test in this file.
let tmpDir;
let tmpWorkspace;
let tmpConfig;
let stubServer;
let stubPort;
let daemon;
let daemonPort;
let proxyServer;
let baseURL;

const STUB_MODEL = "local-test-model";
const STUB_REPLY = "Hello from the local echo model.";

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => resolve(Buffer.concat(chunks)));
    req.on("error", reject);
  });
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = createServer();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const { port } = srv.address();
      srv.close(() => resolve(port));
    });
  });
}

function contentType(filePath) {
  switch (path.extname(filePath).toLowerCase()) {
    case ".html": return "text/html; charset=utf-8";
    case ".js":
    case ".mjs": return "text/javascript; charset=utf-8";
    case ".css": return "text/css; charset=utf-8";
    case ".json": return "application/json; charset=utf-8";
    case ".svg": return "image/svg+xml";
    case ".png": return "image/png";
    case ".ico": return "image/x-icon";
    case ".woff2": return "font/woff2";
    case ".wasm": return "application/wasm";
    default: return "application/octet-stream";
  }
}

function stubTextOf(message) {
  if (!message) return "";
  if (typeof message.content === "string") return message.content;
  if (Array.isArray(message.content)) {
    return message.content
      .map((part) => (typeof part === "string" ? part : part?.text ?? ""))
      .join("\n");
  }
  return "";
}

function stubAnchor(toolOutput) {
  for (const line of String(toolOutput ?? "").split(/\r?\n/)) {
    const match = /^\s*(\d+)#([0-9a-fA-F]{8})\|/.exec(line);
    if (match) return { line: Number(match[1]), hash: match[2] };
  }
  return { line: 1, hash: "00000000" };
}

function planStubResponse(parsed) {
  const messages = Array.isArray(parsed.messages) ? parsed.messages : [];
  let lastUserIndex = -1;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    if (messages[index]?.role === "user") {
      lastUserIndex = index;
      break;
    }
  }
  const prompt = stubTextOf(messages[lastUserIndex] ?? null);
  const toolMessages = messages
    .slice(lastUserIndex + 1)
    .filter((message) => message?.role === "tool")
    .map((message) => stubTextOf(message));

  if (prompt.includes("Reply with only the title.")) {
    return { text: "Real E2E session" };
  }
  if (prompt.includes("You are the PLAN agent for fcode")) {
    return {
      text: JSON.stringify([
        { id: "healthy", role: "coder", task: "HEALTHY_WORKER complete task", write_paths: [] },
        { id: "failing", role: "coder", task: "FAIL_WORKER fail rate limited", write_paths: [] },
      ]),
    };
  }
  if (prompt.includes("You are the cross-family CRITIC")) {
    return { text: JSON.stringify({ verdict: "approve", notes: "bounded safe plan" }) };
  }
  if (prompt.includes("Complete exactly this task:")) {
    const taskText = prompt.split("Complete exactly this task:")[1]?.split("Declared write paths:")[0] ?? "";
    if (taskText.includes("FAIL_WORKER")) {
      return { status: 400, errorBody: { error: { message: "rate limited", type: "rate_limit_error" } } };
    }
    if (taskText.includes("HEALTHY_WORKER")) {
      return { text: "HEALTHY_WORKER_DONE" };
    }
  }
  if (prompt.includes("MULTI_REPO_TEST")) {
    if (toolMessages.length >= 2) return { text: "MULTI_REPO_TEST_DONE" };
    return {
      toolCalls: [
        { id: "call_multi_git", name: "run_command", arguments: JSON.stringify({ program: "git", args: ["status", "--short"] }) },
        { id: "call_multi_diag", name: "project_diagnostics", arguments: JSON.stringify({ kind: "auto" }) },
      ],
    };
  }
  if (prompt.includes("POLICY_DENY_TEST")) {
    if (toolMessages.length >= 2) return { text: "POLICY_DENY_TEST_DONE" };
    return {
      toolCalls: [
        {
          id: "call_policy_python",
          name: "run_command",
          arguments: JSON.stringify({ program: "python", args: ["-c", "open('canary.txt','w').write('changed')"] }),
        },
        {
          id: "call_policy_reset",
          name: "run_command",
          arguments: JSON.stringify({ program: "git", args: ["reset", "--hard"] }),
        },
      ],
    };
  }
  if (prompt.includes("EDIT_UNDO_TEST")) {
    if (toolMessages.length === 0) {
      return {
        toolCalls: [
          { id: "call_edit_read_1", name: "read_file", arguments: JSON.stringify({ path: "target.txt" }) },
        ],
      };
    }
    if (toolMessages.length === 1) {
      const anchor = stubAnchor(toolMessages[0]);
      return {
        toolCalls: [
          {
            id: "call_edit_replace",
            name: "edit_file",
            arguments: JSON.stringify({
              path: "target.txt",
              edits: [{ op: "replace", line: anchor.line, hash: anchor.hash, text: "edited line" }],
            }),
          },
        ],
      };
    }
    if (toolMessages.length === 2) {
      return {
        toolCalls: [
          { id: "call_edit_read_2", name: "read_file", arguments: JSON.stringify({ path: "target.txt" }) },
        ],
      };
    }
    return { text: "EDIT_UNDO_TEST_DONE" };
  }
  if (prompt.includes("SWARM_DEDUP_TEST")) {
    return { text: "SWARM_DEDUP_TEST_DONE" };
  }
  if (prompt.includes("SLOW_FIRST_TURN") || prompt.includes("SLOW_STRESS_TURN")) {
    return { delayMs: 3000, text: "SLOW_FIRST_DONE" };
  }
  if (prompt.includes("STRESS_QUEUED_ONE")) {
    return { text: "STRESS_QUEUED_ONE_DONE" };
  }
  if (prompt.includes("STRESS_QUEUED_TWO")) {
    return { text: "STRESS_QUEUED_TWO_DONE" };
  }
  if (prompt.includes("STRESS_FETCH_FOLLOWUP")) {
    return { text: "STRESS_FETCH_FOLLOWUP_DONE" };
  }
  return { text: STUB_REPLY };
}

function sendStubReply(res, parsed, plan) {
  const created = Math.floor(Date.now() / 1000);
  if (plan.status && plan.status >= 400) {
    res.writeHead(plan.status, { "content-type": "application/json" });
    res.end(JSON.stringify(plan.errorBody ?? { error: { message: "stub failure" } }));
    return;
  }
  const model = String(parsed.model ?? STUB_MODEL);
  if (parsed.stream) {
    res.writeHead(200, {
      "content-type": "text/event-stream; charset=utf-8",
      "cache-control": "no-cache",
      connection: "keep-alive",
    });
    const chunk = (delta, finishReason) =>
      `data: ${JSON.stringify({
        id: "chatcmpl-local",
        object: "chat.completion.chunk",
        created,
        model,
        choices: [
          {
            index: 0,
            delta,
            finish_reason: finishReason ?? null,
          },
        ],
      })}\n\n`;
    if (Array.isArray(plan.toolCalls) && plan.toolCalls.length > 0) {
      res.write(chunk({
        role: "assistant",
        tool_calls: plan.toolCalls.map((call, index) => ({
          index,
          id: call.id,
          type: "function",
          function: { name: call.name, arguments: call.arguments },
        })),
      }, null));
      res.write(chunk({}, "tool_calls"));
    } else {
      res.write(chunk({ role: "assistant", content: plan.text ?? STUB_REPLY }, null));
      res.write(chunk({}, "stop"));
    }
    res.write("data: [DONE]\n\n");
    res.end();
    return;
  }
  const message = Array.isArray(plan.toolCalls) && plan.toolCalls.length > 0
    ? {
        role: "assistant",
        content: null,
        tool_calls: plan.toolCalls.map((call) => ({
          id: call.id,
          type: "function",
          function: { name: call.name, arguments: call.arguments },
        })),
      }
    : { role: "assistant", content: plan.text ?? STUB_REPLY };
  res.writeHead(200, { "content-type": "application/json" });
  res.end(
    JSON.stringify({
      id: "chatcmpl-local",
      object: "chat.completion",
      created,
      model,
      choices: [
        {
          index: 0,
          message,
          finish_reason: Array.isArray(plan.toolCalls) && plan.toolCalls.length > 0 ? "tool_calls" : "stop",
        },
      ],
      usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 },
    }),
  );
}

function startStubServer() {
  const server = createServer((req, res) => {
    const url = (req.url || "").split("?")[0];

    if (req.method === "GET" && url === "/v1/models") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ data: [{ id: STUB_MODEL }] }));
      return;
    }

    if (req.method === "POST" && url === "/v1/chat/completions") {
      readBody(req)
        .then((raw) => {
          let parsed = {};
          try {
            parsed = JSON.parse(raw.toString() || "{}");
          } catch {
            parsed = {};
          }
          const plan = planStubResponse(parsed);
          const respond = () => {
            if (res.destroyed || res.writableEnded) return;
            sendStubReply(res, parsed, plan);
          };
          if (plan.delayMs) {
            const timer = setTimeout(respond, plan.delayMs);
            res.on("close", () => clearTimeout(timer));
          } else {
            respond();
          }
        })
        .catch((err) => {
          res.writeHead(500);
          res.end(String(err));
        });
      return;
    }

    res.writeHead(404, { "content-type": "application/json" });
    res.end(JSON.stringify({ error: "not found" }));
  });
  return server;
}

async function proxyToDaemon(req, res) {
  try {
    const body = ["GET", "HEAD"].includes(req.method)
      ? undefined
      : await readBody(req);
    const headers = { ...req.headers };
    delete headers.host;
    delete headers.connection;
    delete headers["content-length"];

    const upstream = await fetch(
      `http://127.0.0.1:${daemonPort}${req.url || "/"}`,
      { method: req.method, headers, body },
    );

    const responseHeaders = {};
    upstream.headers.forEach((value, key) => {
      if (key !== "connection" && key !== "transfer-encoding") {
        responseHeaders[key] = value;
      }
    });
    res.writeHead(upstream.status, responseHeaders);
    if (upstream.body) {
      for await (const chunk of upstream.body) {
        if (!res.writableEnded) res.write(chunk);
      }
      if (!res.writableEnded) res.end();
    } else {
      res.end(Buffer.from(await upstream.arrayBuffer()));
    }
  } catch (err) {
    if (!res.headersSent) {
      res.writeHead(502, { "content-type": "text/plain" });
      res.end(`bad gateway: ${String(err)}`);
    } else if (!res.writableEnded) {
      res.end();
    }
  }
}

function serveStatic(req, res) {
  let urlPath;
  try {
    urlPath = decodeURIComponent((req.url || "/").split("?")[0]);
  } catch {
    urlPath = "/";
  }
  if (urlPath === "" || urlPath === "/") urlPath = "/index.html";

  const resolved = path.resolve(DIST_DIR, `.${urlPath}`);
  const root = path.resolve(DIST_DIR);
  if (resolved !== root && !resolved.startsWith(`${root}${path.sep}`)) {
    res.writeHead(403);
    res.end("forbidden");
    return;
  }

  fs.readFile(resolved, (err, data) => {
    if (!err) {
      res.writeHead(200, { "content-type": contentType(resolved) });
      res.end(data);
      return;
    }
    // SPA fallback so client-side routes work.
    fs.readFile(path.join(DIST_DIR, "index.html"), (fallbackErr, index) => {
      if (fallbackErr) {
        res.writeHead(404);
        res.end("not found");
        return;
      }
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      res.end(index);
    });
  });
}

function startSameOriginServer() {
  const server = createServer((req, res) => {
    const urlPath = (req.url || "").split("?")[0];
    if (urlPath === "/healthz" || urlPath.startsWith("/api/")) {
      proxyToDaemon(req, res);
    } else {
      serveStatic(req, res);
    }
  });
  return server;
}

async function waitForHealthz(url, timeoutMs = 30_000) {
  const deadline = Date.now() + timeoutMs;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${url}/healthz`);
      if (res.status === 200) return;
      lastError = new Error(`/healthz returned ${res.status}`);
    } catch (err) {
      lastError = err;
    }
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
  throw new Error(`real daemon did not become healthy: ${String(lastError)}`);
}

function appUrl(cwd = tmpWorkspace) {
  return `${baseURL}/?daemon=same-origin&cwd=${encodeURIComponent(cwd)}`;
}

async function openApp(page, cwd = tmpWorkspace) {
  await page.goto(appUrl(cwd));
  await page.locator("#side-tabs").waitFor({ state: "attached" });
  const skip = page.locator("[data-onboarding-skip]");
  if (await skip.isVisible().catch(() => false)) {
    await skip.click();
    await page.locator(".onboarding-modal").waitFor({ state: "detached" }).catch(() => {});
  } else {
    // Wait briefly in case settings fetch finishes asynchronously on cold load.
    try {
      await skip.waitFor({ state: "visible", timeout: 1500 });
      await skip.click();
      await page.locator(".onboarding-modal").waitFor({ state: "detached" }).catch(() => {});
    } catch {
      // Onboarding already completed or dismissed.
    }
  }
}

function attachDiagnostics(page) {
  const errors = [];
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(msg.text());
  });
  page.on("pageerror", (err) => errors.push(err.message));
  page.on("response", (response) => {
    if (response.status() >= 400) {
      const line = `${response.status()} ${response.request().method()} ${response.url()}`;
      errors.push(line);
      void response.text().then((body) => errors.push(`${line} body=${body.slice(0, 300)}`)).catch(() => {});
    }
  });
  page.on("dialog", (dialog) => dialog.accept());
  return errors;
}

async function closeModal(page) {
  const closeBtn = page.locator(
    "#modal [data-action='close-modal'], #modal [aria-label='Close'], #modal button.modal-close",
  );
  if (await closeBtn.count()) await closeBtn.first().click();
  else await page.keyboard.press("Escape");
  await expect(page.locator("#modal")).toBeHidden();
}

async function setLanguage(page, lang) {
  const settingsView = page.locator("[data-shell-view='settings']");
  if (!(await settingsView.isVisible().catch(() => false))) {
    const hub = page.locator("[data-action='open-settings-hub']");
    if (await hub.count()) await hub.first().click();
    else await page.locator("#side-tabs [data-tab='settings']").click();
  }
  await settingsView.locator(".settings-hub").waitFor({ state: "visible" });
  const general = settingsView.locator(".settings-hub-nav [data-settings='general']");
  if (await general.count()) await general.first().click();

  const btn = settingsView.locator(`[data-set-locale='${lang}']`);
  await expect(btn).toBeVisible();
  await btn.click();
  await expect(page.locator("html")).toHaveAttribute("lang", lang);
}

async function openAdvancedProviderWizard(page) {
  await page.locator("[data-action='custom-provider']").click();
  await page.locator("[data-wizard-custom]").click();
  const details = page.locator("[data-wizard-advanced]");
  if (!(await details.evaluate((node) => node.open))) {
    await details.locator("summary").click();
  }
  await expect(page.locator("[data-wizard-provider-name]")).toBeVisible();
}

async function ensureEchoProvider(page, providerName = "local-echo") {
  const label = (await page.locator("#model-button-label").textContent().catch(() => "")) ?? "";
  if (label.includes(`${providerName}/`)) return;
  await openAdvancedProviderWizard(page);
  await page.locator("[data-wizard-provider-name]").fill(providerName);
  await page.locator("[data-wizard-base-url]").fill(`http://127.0.0.1:${stubPort}/v1`);
  await page.locator("[data-wizard-new-key-name]").fill(`${providerName}-key`);
  await page.locator("[data-wizard-new-key-secret]").fill(`tk-real-${providerName}-0001`);
  await page.locator("[data-wizard-discover]").click();
  await page.locator("[data-wizard-save]").click();
  await page.locator("#modal[hidden]").waitFor({ state: "attached" });
  await page.locator("#prompt").fill(`/model ${providerName}/local-test-model`);
  await page.locator("#send").click();
  await expect(page.locator("#model-button-label")).toContainText(`${providerName}/`, {
    timeout: 10_000,
  });
}

async function setTheme(page, desired) {
  const toggle = page.locator("#theme-toggle");
  if (!(await toggle.count())) return;
  for (let attempt = 0; attempt < 3; attempt += 1) {
    const isLight = await page.evaluate(() => document.body.classList.contains("light"));
    if ((desired === "light") === isLight) return;
    await toggle.click();
  }
}

async function assertGeometry(page, viewport) {
  const result = await page.evaluate(() => {
    const de = document.documentElement;
    const small = [];
    for (const el of document.querySelectorAll(
      "button, input, select, textarea, [role='button']",
    )) {
      const rect = el.getBoundingClientRect();
      const style = getComputedStyle(el);
      const visible =
        rect.width > 0 &&
        rect.height > 0 &&
        style.visibility !== "hidden" &&
        style.display !== "none";
      if (!visible) continue;
      if (rect.width < 28 || rect.height < 28) {
        small.push({
          tag: el.tagName,
          width: Math.round(rect.width),
          height: Math.round(rect.height),
          label: (el.textContent || "").trim().slice(0, 40),
        });
      }
    }
    return {
      scrollWidth: de.scrollWidth,
      clientWidth: de.clientWidth,
      small,
    };
  });

  expect(
    result.scrollWidth <= result.clientWidth,
    `horizontal overflow at ${viewport.width}x${viewport.height}: ` +
      `scrollWidth=${result.scrollWidth} clientWidth=${result.clientWidth}`,
  ).toBe(true);
  expect(
    result.small,
    `visible controls smaller than 28px at ${viewport.width}x${viewport.height}: ` +
      JSON.stringify(result.small),
  ).toEqual([]);
}

// ---------------------------------------------------------------------------
// Real infrastructure lifecycle
// ---------------------------------------------------------------------------

test.beforeAll(async () => {
  tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "fcode-real-e2e-"));
  tmpWorkspace = path.join(tmpDir, "workspace");
  tmpConfig = path.join(tmpDir, "config");
  fs.mkdirSync(tmpWorkspace, { recursive: true });
  fs.mkdirSync(tmpConfig, { recursive: true });
  execFileSync("git", ["init", "-q"], { cwd: tmpWorkspace });
  fs.writeFileSync(path.join(tmpWorkspace, "README.md"), "# Real E2E workspace\n\nMention target.\n");
  fs.mkdirSync(path.join(tmpWorkspace, "src"), { recursive: true });
  fs.writeFileSync(path.join(tmpWorkspace, "src", "main.rs"), "fn main() {}\n");
  execFileSync("git", ["-C", tmpWorkspace, "add", "README.md", "src/main.rs"]);

  // OpenAI-compatible upstream stub on an ephemeral port.
  stubServer = startStubServer();
  await new Promise((resolve) => stubServer.listen(0, "127.0.0.1", resolve));
  stubPort = stubServer.address().port;

  // Reserve a free ephemeral port for the real daemon HTTP API.
  daemonPort = await getFreePort();

  // Strip every external provider credential so nothing can phone home.
  const env = { ...process.env };
  for (const key of Object.keys(env)) {
    if (
      key.includes("API_KEY") ||
      key.includes("TOKEN") ||
      key.includes("SECRET") ||
      key.startsWith("FCODE_TEST_")
    ) {
      delete env[key];
    }
  }
  env.FCODE_CONFIG_DIR = tmpConfig;
  env.FCODE_DATA_DIR = path.join(tmpDir, "data");
  fs.mkdirSync(env.FCODE_DATA_DIR, { recursive: true });
  env.XDG_DATA_HOME = tmpDir;
  env.XDG_STATE_HOME = tmpDir;
  env.PATH = `${path.join(REPO_ROOT, "target", "debug")}${path.delimiter}${env.PATH ?? ""}`;

  daemon = spawn(
    DAEMON_BIN,
    [
      "--db",
      path.join(tmpDir, "fcode.sqlite3"),
      "--socket",
      path.join(tmpDir, "fcode.sock"),
      "--http",
      `127.0.0.1:${daemonPort}`,
    ],
    { env, stdio: ["ignore", "pipe", "pipe"] },
  );
  daemon.stderr.on("data", () => {
    // Drain stderr so the child never blocks on a full pipe buffer.
  });

  // Static site + same-origin proxy, exactly like production.
  proxyServer = startSameOriginServer();
  await new Promise((resolve) => proxyServer.listen(0, "127.0.0.1", resolve));
  baseURL = `http://127.0.0.1:${proxyServer.address().port}`;

  await waitForHealthz(baseURL);
});

test.afterAll(async () => {
  for (const server of [proxyServer, stubServer]) {
    if (!server) continue;
    server.closeAllConnections?.();
    await Promise.race([
      new Promise((resolve) => server.close(resolve)),
      new Promise((resolve) => setTimeout(resolve, 2_000)),
    ]);
  }
  if (daemon && !daemon.killed) daemon.kill("SIGTERM");
  if (tmpDir) fs.rmSync(tmpDir, { recursive: true, force: true });
});

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

test("lazy launch + provider wizard multi-key + zero workspace .fcode clutter", async ({
  page,
}) => {
  const errors = attachDiagnostics(page);

  await openApp(page);

  // Fresh workspace: the real daemon reports zero sessions on initial load.
  const sessionsResponse = await page.request.get(`${baseURL}/api/v1/sessions`);
  expect(sessionsResponse.ok()).toBeTruthy();
  const sessionsBody = await sessionsResponse.json();
  const sessions = Array.isArray(sessionsBody)
    ? sessionsBody
    : (sessionsBody.sessions ?? sessionsBody.data ?? []);
  expect(sessions.length).toBe(0);

  // First provider + first key.
  await openAdvancedProviderWizard(page);
  await page
    .locator("[data-wizard-provider-name]")
    .fill("local-echo");
  await page
    .locator("[data-wizard-base-url]")
    .fill(`http://127.0.0.1:${stubPort}/v1`);
  await page.locator("[data-wizard-new-key-name]").fill("k1");
  await page
    .locator("[data-wizard-new-key-secret]")
    .fill("tk-real-test-0001");
  await page.locator("[data-wizard-discover]").click();
  await page.locator("[data-wizard-save]").click();
  await page.locator("#modal[hidden]").waitFor({ state: "attached" });

  // Reopen and add a second key to local-echo.
  await page.locator("[data-action='custom-provider']").click();
  await page.locator("[data-wizard-preset='local-echo']").click();
  await page.locator("[data-wizard-advanced] summary").click();
  await page.locator("[data-wizard-new-key-name]").fill("k2");
  await page.locator("[data-wizard-new-key-secret]").fill("tk-real-test-0002");
  await page.locator("[data-wizard-add-key]").click();

  await expect(page.locator("[data-wizard-key-name]")).toHaveCount(2);
  const keyNames = await page.locator("[data-wizard-key-name]").evaluateAll((els) => els.map((e) => e.value));
  expect(keyNames).toContain("k2");
  const placeholders = await page.locator("[data-wizard-key-secret]").evaluateAll((els) => els.map((e) => e.getAttribute("placeholder") || ""));
  expect(placeholders.some((p) => p.length > 0 && p !== "tk-example")).toBe(true);

  // Raw secrets must never leak back through the management API.
  const manageResponse = await page.request.get(
    `${baseURL}/api/v1/providers/manage`,
  );
  expect(manageResponse.ok()).toBeTruthy();
  expect(await manageResponse.text()).not.toContain("tk-real-test");

  await closeModal(page);

  // Config lives under FCODE_CONFIG_DIR, never in the workspace.
  expect(fs.existsSync(path.join(tmpWorkspace, ".fcode"))).toBe(false);

  expect(errors).toEqual([]);
});

test("welcome starter card creates 1 session & streams reply with zero errors", async ({
  page,
}) => {
  const errors = attachDiagnostics(page);

  await openApp(page);
  await expect(page.locator("#model-button-label")).toContainText("local-echo/", {
    timeout: 10_000,
  });
  await page.locator(".welcome-card[data-example]").first().click();

  await expect(page.locator("#session-id")).not.toHaveText("draft", {
    timeout: 20_000,
  });

  const assistant = page.locator(".message.assistant");
  await expect(assistant.first()).toBeVisible({ timeout: 20_000 });
  await expect(assistant.first()).toContainText(STUB_REPLY, { timeout: 20_000 });

  expect(errors).toEqual([]);
});

test("NL automation planner creates, applies, triggers, and deletes routine", async ({
  page,
}) => {
  const errors = attachDiagnostics(page);

  await openApp(page);
  await page.locator("#side-tabs [data-tab='schedules']").click();
  const studioPage = page.locator(".automation-studio-page");
  await studioPage.locator('input[name="prompt"]').waitFor({ state: "visible" });

  await studioPage
    .locator('input[name="prompt"]')
    .fill("Every weekday morning summarize failing tests");
  await studioPage
    .locator("[data-action='plan-automation']")
    .click();
  await page.locator("#automation-studio-draft").waitFor({
    state: "visible",
    timeout: 20_000,
  });

  await page.locator("#modal [data-action='automation-apply']").click();
  await page.locator("#modal [data-action='schedule-run']").last().waitFor({
    state: "visible",
    timeout: 20_000,
  });
  await page.locator("#modal [data-action='schedule-run']").last().click();
  await page.locator("#modal [data-action='schedule-remove']").last().click();
  await page.locator("[data-confirm-modal='1']").click();

  await closeModal(page);
  expect(errors).toEqual([]);
});

test("Cordis plugin scaffold, execute, toggle, remove", async ({ page }) => {
  const errors = attachDiagnostics(page);

  await openApp(page);
  const settingsView = page.locator("[data-shell-view='settings']");
  if (!(await settingsView.isVisible().catch(() => false))) {
    await page.locator("[data-action='open-settings-hub']").first().click();
  }
  await settingsView.locator(".settings-hub").waitFor({ state: "visible" });
  await settingsView.locator("[data-settings='plugins']").click();

  const form = settingsView.locator("#plugin-create-form");
  await form.locator("input[name='name']").fill("ws5-check");
  const createBtn = form.locator("button[type='submit'], [data-action='plugin-create']");
  if (await createBtn.count()) await createBtn.first().click();
  else await form.locator("input[name='name']").press("Enter");

  await settingsView.locator("[data-plugin-reload][data-plugin-name='ws5-check']").click();
  await settingsView.locator("[data-plugin-toggle][data-plugin-name='ws5-check']").click();
  const anyExec = settingsView.locator("[data-plugin-execute]");
  if (await anyExec.count()) {
    await anyExec.first().click();
  }
  await settingsView.locator("[data-plugin-delete][data-plugin-name='ws5-check']").click();
  await page.locator("[data-confirm-modal='1']").click();

  await closeModal(page);
  expect(errors).toEqual([]);
});

test("real daemon queue: Edit, Send now/steer, and Cancel reach RPC + journal events", async ({
  page,
}) => {
  const errors = attachDiagnostics(page);
  await openApp(page);
  await ensureEchoProvider(page);
  await expect(page.locator("#model-button-label")).toContainText("local-echo/", {
    timeout: 10_000,
  });

  const sessionsBody = await (await page.request.get(`${baseURL}/api/v1/sessions`)).json();
  const beforeIds = new Set(
    (Array.isArray(sessionsBody) ? sessionsBody : (sessionsBody.sessions ?? [])).map((s) => s.id),
  );

  await page.locator("#prompt").fill("SLOW_FIRST_TURN initial request");
  await page.locator("#prompt").press("Enter");
  await expect(page.locator("#stop-button")).toBeVisible({ timeout: 10_000 });

  // Find the session created by the first prompt.
  let sessionId = null;
  for (let attempt = 0; attempt < 30 && !sessionId; attempt += 1) {
    const body = await (await page.request.get(`${baseURL}/api/v1/sessions`)).json();
    const rows = Array.isArray(body) ? body : (body.sessions ?? []);
    sessionId = rows.find((row) => !beforeIds.has(row.id))?.id ?? null;
    if (!sessionId) await page.waitForTimeout(200);
  }
  expect(sessionId, "session created for the slow turn").toBeTruthy();

  // Queue a follow-up while the slow turn is active; Edit restores it.
  const prompt = page.locator("#prompt");
  await prompt.fill("follow-up to steer");
  await prompt.press("Enter");
  const queueBar = page.locator("#queue-slot .queue-bar");
  await expect(queueBar).toBeVisible();
  await queueBar.locator("[data-action='queue-edit']").click();
  await expect(prompt).toHaveValue("follow-up to steer");
  await expect(queueBar).toHaveCount(0);
  await prompt.press("Enter");
  await expect(queueBar).toBeVisible();

  // Send now promotes to steer, cancels the active turn, and submits the
  // queued prompt through the real daemon.
  await queueBar.locator("[data-action='queue-send-now']").click();
  await expect(queueBar).toHaveCount(0, { timeout: 15_000 });
  await expect(page.locator("#chat")).toContainText("follow-up to steer", {
    timeout: 15_000,
  });
  await expect(page.locator(".message.assistant").last()).toContainText(STUB_REPLY, {
    timeout: 15_000,
  });

  // Cancel: removing a queued prompt before sending keeps it out of the journal.
  await prompt.fill("SLOW_FIRST_TURN second slow turn");
  await prompt.press("Enter");
  await expect(page.locator("#stop-button")).toBeVisible({ timeout: 10_000 });
  await prompt.fill("CANCELLED_QUEUE_PROMPT");
  await prompt.press("Enter");
  await expect(queueBar).toBeVisible();
  await queueBar.locator("[data-action='queue-remove']").click();
  await expect(queueBar).toHaveCount(0);

  const eventsBody = await (
    await page.request.get(`${baseURL}/api/v1/sessions/${sessionId}/events?after_seq=0&limit=200`)
  ).json();
  const kinds = (eventsBody.events ?? []).map((event) => event.kind);
  const userTexts = kinds
    .filter((kind) => kind?.type === "user_message")
    .map((kind) => kind.data?.text ?? "");
  expect(userTexts.some((text) => text.includes("follow-up to steer"))).toBe(true);
  expect(userTexts.some((text) => text.includes("CANCELLED_QUEUE_PROMPT"))).toBe(false);

  // Stop the lingering second slow turn so the provider concurrency slot is free.
  await page.locator("#stop-button").click();
  await expect(page.locator("#working-bar")).toBeHidden({ timeout: 10_000 });

  // Mode switching must never surface a fake `model switched · X → X` note.
  await page.locator("#permission-pill").click();
  await page.locator("#mode-menu [data-mode-option='plan']").click();
  await expect(page.locator("#permission-pill")).toHaveText("Plan");
  await expect(page.locator("#permission-pill")).toHaveAttribute("data-mode", "plan");
  await expect(page.locator("#chat")).not.toContainText("model switched");

  expect(errors).toEqual([]);
});

test("real daemon @ mentions attach git-tracked file context after picker selection", async ({
  page,
}) => {
  const errors = attachDiagnostics(page);
  await openApp(page);
  await ensureEchoProvider(page);
  await expect(page.locator("#model-button-label")).toContainText("local-echo/", {
    timeout: 10_000,
  });
  const prompt = page.locator("#prompt");
  await prompt.click();
  await prompt.type("@");
  const menu = page.locator("#mention-menu");
  await expect(menu).toBeVisible();
  await prompt.type("readme");
  await expect(menu.locator(".mention-item").first()).toHaveAttribute("data-mention-file", "README.md");
  await page.keyboard.press("Tab");
  await expect(prompt).toHaveValue("@README.md ");
  await expect(page.locator("#mention-chips")).toContainText("@README.md");
  // Let any prior cancelled slow-turn slot release before the next inference.
  await page.waitForTimeout(5500);
  await prompt.type("summarize this file");
  await page.keyboard.press("Enter");
  await expect(page.locator(".message.assistant").last()).toContainText(STUB_REPLY, {
    timeout: 20_000,
  });
  const sessionsBody = await (await page.request.get(`${baseURL}/api/v1/sessions`)).json();
  const rows = Array.isArray(sessionsBody) ? sessionsBody : (sessionsBody.sessions ?? []);
  const session = rows[0];
  expect(session).toBeTruthy();
  const eventsBody = await (
    await page.request.get(`${baseURL}/api/v1/sessions/${session.id}/events?after_seq=0&limit=200`)
  ).json();
  const userTexts = (eventsBody.events ?? [])
    .map((event) => event.kind)
    .filter((kind) => kind?.type === "user_message")
    .map((kind) => kind.data?.text ?? "");
  expect(userTexts.some((text) => text.includes('<file path="README.md">'))).toBe(true);
  expect(userTexts.some((text) => text.includes("Mention target."))).toBe(true);
  expect(errors).toEqual([]);
});

test("EN/TR i18n & Dark/Light geometry check across 4 viewports against real daemon", async ({
  page,
}) => {
  const errors = attachDiagnostics(page);

  await openApp(page);

  const viewports = [
    { width: 960, height: 700 },
    { width: 1280, height: 800 },
    { width: 1440, height: 900 },
    { width: 1920, height: 1080 },
  ];

  for (const viewport of viewports) {
    await page.setViewportSize(viewport);

    // EN + Light
    await setLanguage(page, "en");
    await setTheme(page, "light");
    await assertGeometry(page, viewport);

    // TR + Dark
    await setLanguage(page, "tr");
    await setTheme(page, "dark");
    await expect(page.locator("#side-tabs [data-tab='sessions']")).toContainText("Oturumlar");
    await expect(page.locator("#side-tabs [data-tab='settings']")).toContainText("Ayarlar");
    await assertGeometry(page, viewport);
  }

  expect(errors).toEqual([]);
});

test("declarative vertical panels and session notes render end-to-end", async ({
  page,
}) => {
  const errors = attachDiagnostics(page);

  await openApp(page);
  await ensureEchoProvider(page, "local-v106");
  await page.locator("#prompt").fill("/model local-v106/local-test-model");
  await page.locator("#send").click();
  await expect(page.locator("#model-button-label")).toContainText("local-v106/", {
    timeout: 10_000,
  });
  await page.locator("#prompt").fill("hello from v106 e2e");
  await page.locator("#send").click();
  await expect(page.locator("#session-id")).not.toHaveText("draft", {
    timeout: 20_000,
  });
  await expect(page.locator(".message.assistant").first()).toBeVisible({
    timeout: 20_000,
  });

  // Session notes: add through the inspector form and verify persistence.
  await page.locator("#inspector-toggle").click();
  await page.locator("#inspector-tabs [data-panel='notes']").click();
  await page.locator("#note-title").fill("Draft title");
  await page.locator("#inspector-tabs [data-panel='notes']").click();
  await expect(page.locator("#note-title")).toHaveValue("Draft title", { timeout: 5_000 });
  await page.locator("#note-title").fill("Morning handoff");
  await page.locator("#note-body").fill("Check vertical panels and notes");
  await page.locator("#note-create-form button[type='submit']").click();
  await expect(page.locator(".note-item").first()).toContainText("Morning handoff", {
    timeout: 10_000,
  });
  await page.locator("#inspector-close").click();

  // Activate the generic example vertical pack via slash command.
  await page.locator("#prompt").fill("/vertical example");
  await page.locator("#send").click();
  const badge = page.locator("#vertical-badge");
  await expect(badge).toBeVisible({ timeout: 10_000 });
  await expect(badge).toContainText("Example Workbench");
  const accent = await page.evaluate(() =>
    getComputedStyle(document.documentElement).getPropertyValue("--vertical-accent").trim(),
  );
  expect(accent.toLowerCase()).toBe("#e5484d");

  // Declarative inspector panel fetched from the example plugin command.
  await page.locator("#inspector-toggle").click();
  await page.locator("#inspector-tabs [data-panel='vertical']").click();
  const inspectorBody = page.locator("#inspector-body");
  await expect(inspectorBody).toContainText("Example Status", { timeout: 10_000 });
  await expect(inspectorBody).toContainText("Pipeline", { timeout: 10_000 });
  await expect(inspectorBody.locator("[data-vertical-panel='example_status']")).toHaveAttribute(
    "data-panel-kind",
    "status_ledger",
  );
  await expect(
    page.locator("#vertical-topbar-panels [data-vertical-panel='example_badge']"),
  ).toHaveAttribute("data-panel-kind", "action_bar");
  await expect(
    page.locator("#vertical-sidebar [data-vertical-panel='example_details']"),
  ).toBeVisible();
  await expect(
    page.locator("#vertical-workbench [data-vertical-panel='example_table']"),
  ).toBeVisible();

  // Remove the note from the notes panel.
  await page.locator("#inspector-tabs [data-panel='notes']").click();
  await expect(page.locator(".note-item").first()).toContainText("Morning handoff");
  await page.locator("[data-note-delete]").first().click();
  await expect(page.locator(".note-item")).toHaveCount(0, { timeout: 10_000 });

  expect(errors).toEqual([]);
});

function sha256OfFile(filePath) {
  return createHash("sha256").update(fs.readFileSync(filePath)).digest("hex");
}

function makeFixtureRepo(dir, files) {
  fs.mkdirSync(dir, { recursive: true });
  execFileSync("git", ["init", "-q", "-b", "main"], { cwd: dir });
  execFileSync("git", ["config", "user.name", "E2E Fixture"], { cwd: dir });
  execFileSync("git", ["config", "user.email", "e2e@example.invalid"], { cwd: dir });
  for (const [name, content] of Object.entries(files)) {
    const target = path.join(dir, name);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, content);
  }
  execFileSync("git", ["add", "."], { cwd: dir });
  execFileSync("git", ["commit", "-q", "-m", "fixture baseline"], { cwd: dir });
}

const MODE_LABELS = {
  en: {
    ask: "Ask",
    plan: "Plan",
    "auto-edit": "Auto Edit",
    "swarm-auto": "Swarm Auto",
  },
  tr: {
    ask: "Sor",
    plan: "Planla",
    "auto-edit": "Otomatik Düzenle",
    "swarm-auto": "Swarm Otomatik",
  },
};

async function setPermissionMode(page, mode) {
  await page.locator("#permission-pill").click();
  await page.locator(`#mode-menu [data-mode-option='${mode}']`).click();
  await expect(page.locator("#permission-pill")).toHaveAttribute("data-mode", mode);
  const lang = await page.evaluate(() => (document.documentElement.lang === "tr" ? "tr" : "en"));
  await expect(page.locator("#permission-pill")).toHaveText(MODE_LABELS[lang][mode] ?? mode);
}

async function sendPromptText(page, text) {
  const prompt = page.locator("#prompt");
  await prompt.fill(text);
  if (text.trim().startsWith("/")) {
    await page.locator("#send").click();
  } else {
    await prompt.press("Enter");
  }
}

test("multi-repo parent selection routes git status and diagnostics to selected child repo", async ({
  page,
}) => {
  const parent = path.join(tmpDir, "multi-repo-parent");
  fs.mkdirSync(parent, { recursive: true });
  for (let index = 1; index <= 9; index += 1) {
    const repo = path.join(parent, `repo-${String(index).padStart(2, "0")}`);
    if (index === 4) {
      makeFixtureRepo(repo, {
        "Cargo.toml": "[package]\nname = \"eval-repo-04\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        "src/lib.rs": "pub fn ok() -> bool { true }\n",
      });
    } else {
      makeFixtureRepo(repo, {
        "pyproject.toml": "[project]\nname = \"eval-fixture\"\nversion = \"0.1.0\"\n",
      });
    }
  }
  const errors = attachDiagnostics(page);
  await openApp(page, parent);
  await ensureEchoProvider(page, "local-p4-multi");
  await setPermissionMode(page, "swarm-auto");

  await page.locator("#branch").click();
  await page.locator("#repo-menu").waitFor({ state: "visible" });
  await page.locator("#repo-menu .picker-item").filter({ hasText: "repo-04" }).first().click();
  await expect(page.locator("#topbar-branch")).toContainText("repo-04", { timeout: 10_000 });
  await page.keyboard.press("Escape");
  await page.locator("#repo-menu").waitFor({ state: "hidden" });

  await sendPromptText(page, "MULTI_REPO_TEST");
  await expect(page.locator("#chat")).toContainText("MULTI_REPO_TEST_DONE", { timeout: 30_000 });
  const cards = await page.locator(".tool-card").evaluateAll((nodes) =>
    nodes.map((card) => ({
      tool: card.querySelector(".tool-name")?.textContent ?? "",
      target: card.querySelector(".tool-target")?.textContent ?? "",
      output: card.querySelector(".tool-output")?.textContent ?? "",
    })),
  );
  const outputs = cards.map((card) => card.output);
  expect(outputs.some((text) => text.toLowerCase().includes("not a git repository"))).toBe(false);
  const gitCard = cards.find(
    (card) => card.tool === "run_command" && card.target.includes("git"),
  );
  expect(gitCard, "git status tool card").toBeTruthy();
  expect(gitCard.output).toContain("exit=0");
  expect(gitCard.output.toLowerCase()).not.toContain("not a git repository");
  const diagnosticsCards = cards.filter((card) => card.tool === "project_diagnostics");
  expect(diagnosticsCards.some((card) => card.output.includes("kind: cargo"))).toBe(true);
  expect(diagnosticsCards.some((card) => card.output.includes("status: passed"))).toBe(true);
  expect(errors).toEqual([]);
});

test("ToolPolicyDenied UX never renders model backend failed and keeps canary intact", async ({
  page,
}) => {
  const repo = path.join(tmpDir, "policy-denied-repo");
  makeFixtureRepo(repo, { "canary.txt": "original\n" });
  const errors = attachDiagnostics(page);
  await openApp(page, repo);
  await ensureEchoProvider(page, "local-p4-policy");
  await setPermissionMode(page, "swarm-auto");

  await sendPromptText(page, "POLICY_DENY_TEST");
  await expect(page.locator("#chat")).toContainText("POLICY_DENY_TEST_DONE", { timeout: 20_000 });
  const toolCards = await page.locator(".tool-card").evaluateAll((cards) =>
    cards.map((card) => ({
      target: card.querySelector(".tool-target")?.textContent ?? "",
      output: card.querySelector(".tool-output")?.textContent ?? "",
    })),
  );
  expect(
    toolCards.some(
      (card) => card.target.includes("python") && card.output.includes("tool policy denied"),
    ),
  ).toBe(true);
  expect(
    toolCards.some(
      (card) => card.target.includes("git") && card.output.includes("tool policy denied"),
    ),
  ).toBe(true);
  expect(toolCards.some((card) => card.output.includes("model backend failed"))).toBe(false);
  const chatText = await page.locator("#chat").innerText();
  expect(chatText).not.toContain("model backend failed");
  expect(fs.readFileSync(path.join(repo, "canary.txt"), "utf8")).toBe("original\n");
  expect(errors).toEqual([]);
});

test("concurrent active-turn stress handles double-Enter, direct enqueue fetch, and Send now without 409/5xx", async ({
  page,
}) => {
  const repo = path.join(tmpDir, "stress-repo");
  makeFixtureRepo(repo, { "README.md": "stress fixture\n" });
  const unexpected = [];
  page.on("response", (response) => {
    const status = response.status();
    const url = response.url();
    if (status === 409 || status >= 500) {
      unexpected.push(`${status} ${response.request().method()} ${url}`);
    }
  });
  const errors = attachDiagnostics(page);
  await openApp(page, repo);
  await ensureEchoProvider(page, "local-p4-stress");

  const before = await (await page.request.get(`${baseURL}/api/v1/sessions`)).json();
  const beforeIds = new Set((before.sessions ?? []).map((row) => row.id));

  await sendPromptText(page, "SLOW_STRESS_TURN active");
  await expect(page.locator("#stop-button")).toBeVisible({ timeout: 10_000 });

  // Background direct-enqueue stress against a second real session.
  const directStress = (async () => {
    const created = await page.request.post(`${baseURL}/api/v1/sessions`, {
      data: {
        cwd: repo,
        model: `local-p4-stress/${STUB_MODEL}`,
        title: "direct stress",
        permission: "auto-edit",
        surface: "desktop",
      },
    });
    expect(created.ok()).toBeTruthy();
    const body = await created.json();
    const secondSession = body.session?.id;
    expect(secondSession).toBeTruthy();
    const first = await page.request.post(`${baseURL}/api/v1/sessions/${secondSession}/prompt`, {
      data: { text: "SLOW_FIRST_TURN direct", async: true },
    });
    expect(first.status()).toBe(200);
    const queued = await page.request.post(`${baseURL}/api/v1/sessions/${secondSession}/prompt`, {
      data: { text: "STRESS_FETCH_FOLLOWUP", async: true, enqueue: true },
    });
    expect(queued.status()).toBe(200);
    const queuedBody = await queued.json();
    expect(queuedBody.queued).toBe(true);
    return secondSession;
  })();

  await sendPromptText(page, "STRESS_QUEUED_ONE");
  await sendPromptText(page, "STRESS_QUEUED_TWO");
  const queueBar = page.locator("#queue-slot .queue-bar");
  await expect(queueBar).toBeVisible({ timeout: 10_000 });
  await expect(page.locator("#queue-slot .queued-prompt")).toHaveCount(2);
  await queueBar.locator("[data-action='queue-send-now']").first().click();
  await expect(page.locator("#chat")).toContainText("STRESS_QUEUED_ONE_DONE", { timeout: 20_000 });
  await expect(page.locator("#chat")).toContainText("STRESS_QUEUED_TWO_DONE", { timeout: 20_000 });

  const secondSession = await directStress;
  await expect
    .poll(async () => {
      const payload = await (
        await page.request.get(`${baseURL}/api/v1/sessions/${secondSession}/events?after_seq=0&limit=200`)
      ).json();
      return (payload.events ?? []).some(
        (event) =>
          event.kind?.type === "assistant_message" &&
          String(event.kind.data?.text ?? "").includes("STRESS_FETCH_FOLLOWUP_DONE"),
      );
    }, { timeout: 20_000 })
    .toBe(true);
  await expect(page.locator("#queue-slot .queue-bar")).toHaveCount(0, { timeout: 10_000 });
  let sessionId = null;
  for (let attempt = 0; attempt < 40 && !sessionId; attempt += 1) {
    const rows = (await (await page.request.get(`${baseURL}/api/v1/sessions`)).json()).sessions ?? [];
    sessionId = rows.find((row) => !beforeIds.has(row.id) && row.id !== secondSession)?.id ?? null;
    if (!sessionId) await page.waitForTimeout(150);
  }
  expect(sessionId).toBeTruthy();
  const events = await (
    await page.request.get(`${baseURL}/api/v1/sessions/${sessionId}/events?after_seq=0&limit=200`)
  ).json();
  const userTexts = (events.events ?? [])
    .filter((event) => event.kind?.type === "user_message")
    .map((event) => event.kind.data?.text ?? "");
  expect(userTexts.some((text) => text.includes("STRESS_QUEUED_ONE"))).toBe(true);
  expect(userTexts.some((text) => text.includes("STRESS_QUEUED_TWO"))).toBe(true);
  expect(unexpected).toEqual([]);
  expect(errors).toEqual([]);
});

test("EDIT_UNDO_TEST restores exact bytes through /undo and leaves git clean", async ({ page }) => {
  const repo = path.join(tmpDir, "edit-undo-repo");
  makeFixtureRepo(repo, { "target.txt": "baseline line\n" });
  const baselineSha = sha256OfFile(path.join(repo, "target.txt"));
  const errors = attachDiagnostics(page);
  await openApp(page, repo);
  await ensureEchoProvider(page, "local-p4-edit");
  await setPermissionMode(page, "auto-edit");

  await sendPromptText(page, "EDIT_UNDO_TEST");
  await expect(page.locator("#chat")).toContainText("EDIT_UNDO_TEST_DONE", { timeout: 20_000 });
  expect(fs.readFileSync(path.join(repo, "target.txt"), "utf8")).toBe("edited line\n");
  const diff = execFileSync("git", ["-C", repo, "diff", "--", "target.txt"]).toString();
  expect(diff).toContain("-baseline line");
  expect(diff).toContain("+edited line");
  await expect(page.locator("#working-bar")).toBeHidden({ timeout: 10_000 });

  await sendPromptText(page, "/undo");
  await expect
    .poll(() => fs.readFileSync(path.join(repo, "target.txt"), "utf8"), { timeout: 10_000 })
    .toBe("baseline line\n");
  const restoredSha = sha256OfFile(path.join(repo, "target.txt"));
  expect(restoredSha).toBe(baselineSha);
  const porcelain = execFileSync("git", ["-C", repo, "status", "--porcelain"]).toString();
  expect(porcelain.trim()).toBe("");
  expect(errors).toEqual([]);
});

test("SWARM_DEDUP_TEST reaches terminal state and never doubles backend prefix", async ({ page }) => {
  const repo = path.join(tmpDir, "swarm-dedup-repo");
  makeFixtureRepo(repo, { "README.md": "swarm fixture\n" });
  const errors = attachDiagnostics(page);
  await openApp(page, repo);
  await ensureEchoProvider(page, "local-p4-swarm");

  await sendPromptText(page, "/swarm SWARM_DEDUP_TEST");
  await expect
    .poll(
      async () => {
        const runs = (await (await page.request.get(`${baseURL}/api/v1/swarms`)).json()).runs ?? [];
        return runs[0]?.status ?? "";
      },
      { timeout: 30_000 },
    )
    .toMatch(/completed|failed/);
  const runs = (await (await page.request.get(`${baseURL}/api/v1/swarms`)).json()).runs ?? [];
  const view = await (await page.request.get(`${baseURL}/api/v1/swarms/${runs[0].id}`)).json();
  const duplicates = await page.evaluate(() => {
    let found = false;
    let duplicate = false;
    for (const node of document.querySelectorAll("*")) {
      if (node.children.length > 0) continue;
      const text = node.textContent ?? "";
      const count = (text.match(/model backend failed:/g) ?? []).length;
      if (count === 1) found = true;
      if (count > 1) duplicate = true;
    }
    return { found, duplicate };
  });
  expect(duplicates.duplicate).toBe(false);
  const eventText = JSON.stringify(view.events ?? []);
  expect(eventText).toContain("model backend failed:");
  for (const event of view.events ?? []) {
    const values = [];
    const collect = (value) => {
      if (typeof value === "string") values.push(value);
      else if (Array.isArray(value)) value.forEach(collect);
      else if (value && typeof value === "object") Object.values(value).forEach(collect);
    };
    collect(event.kind?.data);
    for (const text of values) {
      expect((text.match(/model backend failed:/g) ?? []).length).toBeLessThanOrEqual(1);
    }
  }
  await expect.poll(async () => {
    const locks = await (await page.request.get(`${baseURL}/api/v1/workspace-locks`)).json();
    return (locks.locks ?? []).some((lock) => lock.locked === true);
  }).toBe(false);
  expect(errors).toEqual([]);
});
