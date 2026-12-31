#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const SCRIPT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "sync-models-dev.mjs",
);

function withTempDir(run) {
  const dir = mkdtempSync(join(tmpdir(), "fcode-sync-models-"));
  try {
    return run(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function runSync(args) {
  return spawnSync(process.execPath, [SCRIPT, ...args], { encoding: "utf8" });
}

function rawProvider(id, modelId, api = "https://example.test/v1") {
  return {
    id,
    name: id,
    api,
    models: {
      [modelId]: {
        id: modelId,
        name: modelId,
        limit: { context: 1024, output: 128 },
      },
    },
  };
}

function rawProviderWithoutEndpoint(id, modelId) {
  const { api: _api, ...provider } = rawProvider(id, modelId);
  return provider;
}

test("--help prints usage and exits successfully", () => {
  const result = runSync(["--help"]);
  assert.equal(result.status, 0);
  assert.match(result.stdout, /usage: node scripts\/sync-models-dev\.mjs/);
});

test("raw catalog maps fireworks-ai and togetherai aliases to canonical providers", () => {
  withTempDir((dir) => {
    const input = join(dir, "input.json");
    const output = join(dir, "catalog.json");
    writeFileSync(
      input,
      JSON.stringify({
        "fireworks-ai": rawProvider("fireworks-ai", "fw-model", "https://alias.example/v1"),
        togetherai: rawProvider("togetherai", "tg-model", ""),
      }),
    );
    const result = runSync(["--input", input, "--output", output]);
    assert.equal(result.status, 0, result.stderr);
    const catalog = JSON.parse(readFileSync(output, "utf8"));
    assert.equal(
      catalog.providers.some((entry) => entry.id === "fireworks-ai" || entry.id === "togetherai"),
      false,
    );
    const fireworks = catalog.providers.find((entry) => entry.id === "fireworks");
    assert.equal(fireworks.tier, "popular");
    assert.equal(fireworks.base_url, "https://api.fireworks.ai/inference/v1");
    assert.deepEqual(fireworks.models.map((model) => model.id), ["fw-model"]);
    const together = catalog.providers.find((entry) => entry.id === "together");
    assert.equal(together.tier, "popular");
    assert.equal(together.base_url, "https://api.together.xyz/v1");
    assert.deepEqual(together.models.map((model) => model.id), ["tg-model"]);
  });
});

test("canonical provider keys win over upstream aliases", () => {
  withTempDir((dir) => {
    const input = join(dir, "input.json");
    const output = join(dir, "catalog.json");
    writeFileSync(
      input,
      JSON.stringify({
        fireworks: rawProvider("fireworks", "canonical-fw"),
        "fireworks-ai": rawProvider("fireworks-ai", "alias-fw"),
        together: rawProvider("together", "canonical-tg"),
        togetherai: rawProvider("togetherai", "alias-tg"),
      }),
    );
    const result = runSync(["--input", input, "--output", output]);
    assert.equal(result.status, 0, result.stderr);
    const catalog = JSON.parse(readFileSync(output, "utf8"));
    const fireworks = catalog.providers.find((entry) => entry.id === "fireworks");
    assert.deepEqual(fireworks.models.map((model) => model.id), ["canonical-fw"]);
    const together = catalog.providers.find((entry) => entry.id === "together");
    assert.deepEqual(together.models.map((model) => model.id), ["canonical-tg"]);
  });
});

test("empty and error-only upstream payloads are rejected before writing", () => {
  withTempDir((dir) => {
    for (const [index, payload] of [{}, { error: "upstream unavailable" }].entries()) {
      const input = join(dir, `input-${index}.json`);
      const output = join(dir, `catalog-${index}.json`);
      writeFileSync(input, JSON.stringify(payload));
      const result = runSync(["--input", input, "--output", output]);
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, /no accepted provider entries/);
      assert.equal(existsSync(output), false);
    }
  });
});

test("unsafe context and output integers are rejected without replacing the output", () => {
  withTempDir((dir) => {
    for (const field of ["context", "output"]) {
      const input = join(dir, `input-${field}.json`);
      const output = join(dir, `catalog-${field}.json`);
      const limit = {
        context: field === "context" ? 18446744073709551615 : 128,
        output: field === "output" ? 18446744073709551615 : 128,
      };
      writeFileSync(
        input,
        `{"openai":{"id":"openai","name":"OpenAI","models":{"gpt-test":{"id":"gpt-test","name":"GPT Test","limit":${JSON.stringify(limit)}}}}}`,
      );
      writeFileSync(output, "existing catalog");
      const result = runSync(["--input", input, "--output", output]);
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, /safe integer range/);
      assert.equal(readFileSync(output, "utf8"), "existing catalog");
    }
  });
});

test("numeric limits containing forbidden tokens are accepted", () => {
  withTempDir((dir) => {
    const input = join(dir, "input.json");
    const output = join(dir, "catalog.json");
    writeFileSync(
      input,
      JSON.stringify({
        openai: {
          ...rawProvider("openai", "gpt-test"),
          models: {
            "gpt-test": {
              id: "gpt-test",
              name: "GPT Test",
              limit: { context: 101750, output: 10170 },
            },
          },
        },
      }),
    );
    const result = runSync(["--input", input, "--output", output]);
    assert.equal(result.status, 0, result.stderr);
    const serialized = readFileSync(output, "utf8");
    assert.match(serialized, /"context":101750/);
    assert.match(serialized, /"output":10170/);
    const catalog = JSON.parse(serialized);
    const openai = catalog.providers.find((entry) => entry.id === "openai");
    assert.equal(openai.models[0].context, 101750);
    assert.equal(openai.models[0].output, 10170);
  });
});

test("forbidden provider and model identifiers are still rejected", () => {
  withTempDir((dir) => {
    const cases = [
      ['bad-1017-model', `{"openai":{"id":"openai","name":"OpenAI","models":{"gpt":{"id":"bad-1017-model","name":"Bad","limit":{"context":101750,"output":10170}}}}}`],
      ['escaped-arcehub', `{"openai":{"id":"openai","name":"OpenAI","models":{"gpt":{"id":"\\u0061rcehub","name":"Escaped","limit":{"context":101750,"output":10170}}}}}`],
      ['bad-1017-provider', `{"bad-1017":{"id":"bad-1017","name":"Deprecated","models":{"gpt":{"id":"gpt","name":"GPT","limit":{"context":101750,"output":10170}}}}}`],
    ];
    for (const [name, payload] of cases) {
      const input = join(dir, `input-${name}.json`);
      const output = join(dir, `catalog-${name}.json`);
      writeFileSync(input, payload);
      writeFileSync(output, "existing catalog");
      const result = runSync(["--input", input, "--output", output]);
      assert.notEqual(result.status, 0, name);
      assert.equal(readFileSync(output, "utf8"), "existing catalog");
    }
  });
});

test("forbidden tokens in other provider string fields are rejected", () => {
  withTempDir((dir) => {
    const input = join(dir, "input.json");
    const output = join(dir, "catalog.json");
    writeFileSync(
      input,
      JSON.stringify({
        acme: {
          id: "acme",
          name: "Acme",
          api: "https://acme.example/v1",
          wire: "bad-1017-wire",
          models: {
            "acme-1": {
              id: "acme-1",
              name: "Acme 1",
              limit: { context: 101750, output: 10170 },
            },
          },
        },
      }),
    );
    writeFileSync(output, "existing catalog");
    const result = runSync(["--input", input, "--output", output]);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /forbidden token/);
    assert.equal(readFileSync(output, "utf8"), "existing catalog");
  });
});

test("unsupported full-catalog tiers are rejected before replacing the output", () => {
  withTempDir((dir) => {
    const input = join(dir, "input.json");
    const output = join(dir, "catalog.json");
    writeFileSync(
      input,
      JSON.stringify({
        version: 1,
        provider_count: 1,
        providers: [
          {
            id: "openai",
            name: "OpenAI",
            tier: "unsupported-tier",
            auth_modes: ["api_key"],
            wire: "openai_responses",
            base_url: "https://api.openai.com/v1",
            api_key_env: "OPENAI_API_KEY",
            doc: "https://platform.openai.com/docs/models",
            local: false,
            models: [
              {
                id: "gpt-test",
                name: "GPT Test",
                context: 128000,
                output: 8192,
                tool_call: true,
                reasoning: false,
              },
            ],
          },
        ],
      }),
    );
    writeFileSync(output, "existing catalog");
    const result = runSync(["--input", input, "--output", output]);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /unsupported tier/);
    assert.equal(readFileSync(output, "utf8"), "existing catalog");
  });
});

test("openai sdk npm packages map to the expected wire", () => {
  withTempDir((dir) => {
    const input = join(dir, "input.json");
    const output = join(dir, "catalog.json");
    writeFileSync(
      input,
      JSON.stringify({
        "responses-sdk": {
          ...rawProvider("responses-sdk", "responses-model"),
          npm: "@ai-sdk/openai",
        },
        "chat-compatible": {
          ...rawProvider("chat-compatible", "compatible-model"),
          npm: "@ai-sdk/openai-compatible",
        },
        "explicit-wire": {
          ...rawProvider("explicit-wire", "explicit-model"),
          npm: "@ai-sdk/openai",
          wire: "anthropic_messages",
        },
      }),
    );
    const result = runSync(["--input", input, "--output", output]);
    assert.equal(result.status, 0, result.stderr);
    const catalog = JSON.parse(readFileSync(output, "utf8"));
    const byId = new Map(catalog.providers.map((entry) => [entry.id, entry]));
    assert.equal(byId.get("responses-sdk").wire, "openai_responses");
    assert.equal(byId.get("chat-compatible").wire, "openai_chat");
    assert.equal(byId.get("explicit-wire").wire, "anthropic_messages");
  });
});

test("preset endpoints survive missing upstream api and base_url", () => {
  withTempDir((dir) => {
    const input = join(dir, "input.json");
    const output = join(dir, "catalog.json");
    writeFileSync(
      input,
      JSON.stringify({
        cerebras: {
          ...rawProviderWithoutEndpoint("cerebras", "llama"),
          npm: "@ai-sdk/cerebras",
        },
        cohere: {
          ...rawProviderWithoutEndpoint("cohere", "command"),
          npm: "@ai-sdk/cohere",
        },
        perplexity: rawProvider(
          "perplexity",
          "sonar",
          "https://upstream.perplexity.example/v1",
        ),
      }),
    );
    const result = runSync(["--input", input, "--output", output]);
    assert.equal(result.status, 0, result.stderr);
    const catalog = JSON.parse(readFileSync(output, "utf8"));
    const byId = new Map(catalog.providers.map((entry) => [entry.id, entry]));
    assert.equal(byId.get("cerebras").base_url, "https://api.cerebras.ai/v1");
    assert.equal(
      byId.get("cohere").base_url,
      "https://api.cohere.com/compatibility/v1",
    );
    assert.equal(
      byId.get("perplexity").base_url,
      "https://upstream.perplexity.example/v1",
    );
  });
});

test("--check compares against the same --input snapshot", () => {
  withTempDir((dir) => {
    const input = join(dir, "input.json");
    const output = join(dir, "catalog.json");
    writeFileSync(input, JSON.stringify({ openai: rawProvider("openai", "gpt-test") }));
    const synced = runSync(["--input", input, "--output", output]);
    assert.equal(synced.status, 0, synced.stderr);

    const upToDate = runSync(["--check", "--input", input, "--output", output]);
    assert.equal(upToDate.status, 0, upToDate.stderr);
    assert.match(upToDate.stdout, /catalog up to date/);

    writeFileSync(
      input,
      JSON.stringify({
        openai: {
          ...rawProvider("openai", "gpt-test"),
          models: {
            "gpt-test": {
              id: "gpt-test",
              name: "GPT Test",
              limit: { context: 4096, output: 128 },
            },
          },
        },
      }),
    );
    const outdated = runSync(["--check", "--input", input, "--output", output]);
    assert.equal(outdated.status, 1);
    assert.match(outdated.stderr, /catalog out of date/);
  });
});
