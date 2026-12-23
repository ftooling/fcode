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

          const created = Math.floor(Date.now() / 1000);
          const lastMessage = Array.isArray(parsed.messages) ? parsed.messages.at(-1) : null;
          const promptText =
            typeof lastMessage?.content === "string"
              ? lastMessage.content
              : JSON.stringify(lastMessage?.content ?? "");
          const respond = () => {
            if (res.destroyed || res.writableEnded) return;
            if (parsed.stream) {
              res.writeHead(200, {
                "content-type": "text/event-stream; charset=utf-8",
                "cache-control": "no-cache",
                connection: "keep-alive",
              });
              const chunk = (content, finishReason) =>
                `data: ${JSON.stringify({
                  id: "chatcmpl-local",
                  object: "chat.completion.chunk",
                  created,
                  model: STUB_MODEL,
                  choices: [
                    {
                      index: 0,
                      delta: content ? { content } : {},
                      finish_reason: finishReason ?? null,
                    },
                  ],
                })}\n\n`;
              res.write(chunk(STUB_REPLY, null));
              res.write(chunk("", "stop"));
              res.write("data: [DONE]\n\n");
              res.end();
              return;
            }

            res.writeHead(200, { "content-type": "application/json" });
            res.end(
              JSON.stringify({
                id: "chatcmpl-local",
                object: "chat.completion",
                created,
                model: STUB_MODEL,
                choices: [
                  {
                    index: 0,
                    message: { role: "assistant", content: STUB_REPLY },
                    finish_reason: "stop",
                  },
                ],
                usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 },
              }),
            );
          };
          // A slow turn gives the real UI time to queue and steer follow-ups
          // while the engine-owned backend step is in flight.
          if (promptText.includes("SLOW_FIRST_TURN")) {
            const timer = setTimeout(respond, 5000);
            res.on("close", () => clearTimeout(timer));
            return;
          }
          respond();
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

function appUrl() {
  return `${baseURL}/?daemon=same-origin&cwd=${encodeURIComponent(tmpWorkspace)}`;
}

async function openApp(page) {
  await page.goto(appUrl());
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
  await expect(page.locator("#permission-pill")).toHaveText("plan");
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
