// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Local loopback OpenAI-compatible provider used by the Windows live E2E
// verification. No network access, no secrets; pattern-driven deterministic
// responses exercise tool calls, slow-turn steering, images, and long scroll.

const { createServer } = require("node:http");
const fs = require("node:fs");

const portFile = process.argv[2] || "";
const host = "127.0.0.1";

function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    req.on("data", (chunk) => chunks.push(chunk));
    req.on("end", () => resolve(Buffer.concat(chunks)));
    req.on("error", reject);
  });
}

function textOf(message) {
  if (!message) return "";
  if (typeof message.content === "string") return message.content;
  if (Array.isArray(message.content)) {
    return message.content
      .map((part) => (typeof part === "string" ? part : part?.text ?? ""))
      .join(" ");
  }
  return "";
}

function imageCount(message) {
  if (!message || !Array.isArray(message.content)) return 0;
  return message.content.filter(
    (part) => part?.type === "image_url" || part?.type === "image" || part?.type === "input_image",
  ).length;
}

function planResponse(parsed) {
  const messages = Array.isArray(parsed.messages) ? parsed.messages : [];
  let lastUserIndex = -1;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    if (messages[index]?.role === "user") {
      lastUserIndex = index;
      break;
    }
  }
  const userMessage = messages[lastUserIndex] ?? null;
  const prompt = textOf(userMessage);
  const after = messages.slice(lastUserIndex + 1);
  const toolMessages = after.filter((message) => message?.role === "tool");
  const images = imageCount(userMessage);

  if (prompt.includes("Reply with only the title.")) {
    return { text: "WSL fixture verification" };
  }
  if (prompt.includes("SLOW_FIRST_TURN")) {
    return { delayMs: 3500, text: "SLOW_FIRST_DONE" };
  }
  if (prompt.includes("LIVE_STEER_FOLLOWUP")) {
    return { text: "LIVE_STEER_DONE" };
  }
  if (prompt.includes("LIVE_IMAGE_TEST")) {
    return { text: `LIVE_IMAGE_DONE images=${images}` };
  }
  if (prompt.includes("LONG_SCROLL_TEST")) {
    return {
      text: Array.from({ length: 140 }, (_, index) => `Line ${index + 1}: neutral transcript content for scroll anchoring verification.`).join("\n"),
    };
  }
  if (prompt.includes("WSL_LS_TEST")) {
    if (toolMessages.length >= 3) return { text: "WSL_LS_TEST_DONE" };
    return {
      toolCalls: [
        {
          id: "call_wsl_ls_1",
          name: "run_command",
          arguments: JSON.stringify({ program: "ls", args: [] }),
        },
        {
          id: "call_wsl_dot_ls_1",
          name: "list_dir",
          arguments: JSON.stringify({ path: "." }),
        },
        {
          id: "call_wsl_dot_read_1",
          name: "read_file",
          arguments: JSON.stringify({ path: "./README.md" }),
        },
      ],
    };
  }
  if (prompt.includes("TOOL_GROUP_TEST")) {
    if (toolMessages.length >= 2) return { text: "TOOL_GROUP_TEST_DONE" };
    return {
      toolCalls: [
        { id: "call_group_1", name: "run_command", arguments: JSON.stringify({ program: "ls", args: [] }) },
        { id: "call_group_2", name: "run_command", arguments: JSON.stringify({ program: "pwd", args: [] }) },
      ],
    };
  }
  return { text: "STUB_OK" };
}

function sendSse(res, plan) {
  if (res.destroyed || res.writableEnded) return;
  res.writeHead(200, {
    "content-type": "text/event-stream; charset=utf-8",
    "cache-control": "no-cache",
    connection: "keep-alive",
  });
  const created = Math.floor(Date.now() / 1000);
  const writeChunk = (delta, finishReason) => {
    res.write(
      `data: ${JSON.stringify({
        id: "chatcmpl-win-stub",
        object: "chat.completion.chunk",
        created,
        model: "win-model",
        choices: [{ index: 0, delta, finish_reason: finishReason ?? null }],
      })}\n\n`,
    );
  };
  if (Array.isArray(plan.toolCalls) && plan.toolCalls.length > 0) {
    writeChunk(
      {
        role: "assistant",
        tool_calls: plan.toolCalls.map((call, index) => ({
          index,
          id: call.id,
          type: "function",
          function: { name: call.name, arguments: call.arguments },
        })),
      },
      null,
    );
    writeChunk({}, "tool_calls");
  } else {
    writeChunk({ role: "assistant", content: plan.text }, null);
    writeChunk({}, "stop");
  }
  res.write("data: [DONE]\n\n");
  res.end();
}

function sendJson(res, plan) {
  if (res.destroyed || res.writableEnded) return;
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
    : { role: "assistant", content: plan.text };
  res.writeHead(200, { "content-type": "application/json" });
  res.end(
    JSON.stringify({
      id: "chatcmpl-win-stub",
      object: "chat.completion",
      created: Math.floor(Date.now() / 1000),
      model: "win-model",
      choices: [{ index: 0, message, finish_reason: Array.isArray(plan.toolCalls) && plan.toolCalls.length > 0 ? "tool_calls" : "stop" }],
      usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 },
    }),
  );
}

const server = createServer((req, res) => {
  const url = (req.url || "").split("?")[0];
  if (req.method === "GET" && url === "/v1/models") {
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ data: [{ id: "win-model" }] }));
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
        const plan = planResponse(parsed);
        const respond = () => {
          if (parsed.stream) sendSse(res, plan);
          else sendJson(res, plan);
        };
        if (plan.delayMs) {
          const timer = setTimeout(respond, plan.delayMs);
          res.on("close", () => clearTimeout(timer));
        } else {
          respond();
        }
      })
      .catch((error) => {
        if (!res.headersSent) {
          res.writeHead(500, { "content-type": "application/json" });
          res.end(JSON.stringify({ error: String(error) }));
        }
      });
    return;
  }
  res.writeHead(404, { "content-type": "application/json" });
  res.end(JSON.stringify({ error: "not found" }));
});

server.listen(0, host, () => {
  const { port } = server.address();
  if (portFile) fs.writeFileSync(portFile, String(port));
  process.stdout.write(`win-stub listening on ${host}:${port}\n`);
});
