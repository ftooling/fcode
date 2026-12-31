#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Sync the embedded provider catalog from models.dev. Zero npm dependencies:
// uses built-in fetch and fs only.
//
// Usage:
//   node scripts/sync-models-dev.mjs
//   node scripts/sync-models-dev.mjs --input mock.json --output /tmp/out.json
//   node scripts/sync-models-dev.mjs --check
//   node scripts/sync-models-dev.mjs --limit-models 12

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(SCRIPT_DIR, "..");
const DEFAULT_OUTPUT = resolve(
  REPO_ROOT,
  "crates/fcode-provider/src/catalog_data.json",
);
const DEFAULT_INPUT_URL = "https://models.dev/api.json";

const FORBIDDEN_TOKENS = ["arcehub", "xingchi", "1017"];

const POPULAR_ORDER = [
  "openai",
  "anthropic",
  "gemini",
  "openrouter",
  "xai",
  "deepseek",
  "mistral",
  "groq",
  "fireworks",
  "together",
  "github-copilot",
  "amazon-bedrock",
  "google-vertex",
  "azure-openai",
];

const LOCAL_ORDER = ["ollama", "lmstudio", "llamacpp", "vllm"];

const SUPPORTED_TIERS = new Set([
  "popular",
  "local",
  "cloud",
  "gateway",
  "custom",
]);

const GATEWAY_IDS = new Set([
  "cloudflare-ai-gateway",
  "helicone",
  "huggingface",
  "vercel",
]);

const POPULAR_SPECS = {
  openai: {
    name: "OpenAI",
    auth_modes: ["api_key", "oauth_device"],
    wire: "openai_responses",
    base_url: "https://api.openai.com/v1",
    api_key_env: "OPENAI_API_KEY",
    doc: "https://platform.openai.com/docs/models",
  },
  anthropic: {
    name: "Anthropic",
    auth_modes: ["api_key", "oauth_device"],
    wire: "anthropic_messages",
    base_url: "https://api.anthropic.com/v1",
    api_key_env: "ANTHROPIC_API_KEY",
    doc: "https://docs.anthropic.com/en/docs/about-claude/models",
  },
  gemini: {
    name: "Google Gemini",
    auth_modes: ["api_key"],
    wire: "gemini_native",
    base_url: "https://generativelanguage.googleapis.com/v1beta",
    api_key_env: "GOOGLE_API_KEY",
    doc: "https://ai.google.dev/gemini-api/docs/models",
  },
  openrouter: {
    name: "OpenRouter",
    auth_modes: ["api_key"],
    wire: "openai_chat",
    base_url: "https://openrouter.ai/api/v1",
    api_key_env: "OPENROUTER_API_KEY",
    doc: "https://openrouter.ai/models",
  },
  xai: {
    name: "xAI",
    auth_modes: ["api_key"],
    wire: "openai_chat",
    base_url: "https://api.x.ai/v1",
    api_key_env: "XAI_API_KEY",
    doc: "https://docs.x.ai/docs/models",
  },
  deepseek: {
    name: "DeepSeek",
    auth_modes: ["api_key"],
    wire: "openai_chat",
    base_url: "https://api.deepseek.com",
    api_key_env: "DEEPSEEK_API_KEY",
    doc: "https://api-docs.deepseek.com/quick_start/pricing",
  },
  mistral: {
    name: "Mistral",
    auth_modes: ["api_key"],
    wire: "openai_chat",
    base_url: "https://api.mistral.ai/v1",
    api_key_env: "MISTRAL_API_KEY",
    doc: "https://docs.mistral.ai/getting-started/models/",
  },
  groq: {
    name: "Groq",
    auth_modes: ["api_key"],
    wire: "openai_chat",
    base_url: "https://api.groq.com/openai/v1",
    api_key_env: "GROQ_API_KEY",
    doc: "https://console.groq.com/docs/models",
  },
  fireworks: {
    name: "Fireworks AI",
    auth_modes: ["api_key"],
    wire: "openai_chat",
    base_url: "https://api.fireworks.ai/inference/v1",
    api_key_env: "FIREWORKS_API_KEY",
    doc: "https://fireworks.ai/docs/",
  },
  together: {
    name: "Together AI",
    auth_modes: ["api_key"],
    wire: "openai_chat",
    base_url: "https://api.together.xyz/v1",
    api_key_env: "TOGETHER_API_KEY",
    doc: "https://docs.together.ai/docs/serverless-models",
  },
  "github-copilot": {
    name: "GitHub Copilot",
    auth_modes: ["api_key", "oauth_device"],
    wire: "openai_chat",
    base_url: "https://api.githubcopilot.com",
    api_key_env: "COPILOT_GITHUB_TOKEN",
    doc: "https://docs.github.com/en/copilot",
  },
  "amazon-bedrock": {
    name: "Amazon Bedrock",
    auth_modes: ["cloud_iam", "api_key"],
    wire: "bedrock",
    base_url: "",
    api_key_env: "AWS_ACCESS_KEY_ID",
    doc: "https://docs.aws.amazon.com/bedrock/latest/userguide/models-supported.html",
  },
  "google-vertex": {
    name: "Google Vertex AI",
    auth_modes: ["cloud_iam", "api_key"],
    wire: "vertex",
    base_url: "",
    api_key_env: "GOOGLE_VERTEX_PROJECT",
    doc: "https://cloud.google.com/vertex-ai/generative-ai/docs/models",
  },
  "azure-openai": {
    name: "Azure OpenAI",
    auth_modes: ["cloud_iam", "api_key"],
    wire: "azure",
    base_url: "",
    api_key_env: "AZURE_RESOURCE_NAME",
    doc: "https://learn.microsoft.com/en-us/azure/ai-services/openai/concepts/models",
  },
};

const LOCAL_PRESETS = [
  {
    id: "ollama",
    name: "Ollama",
    tier: "local",
    auth_modes: ["local_auto", "api_key"],
    wire: "ollama",
    base_url: "http://127.0.0.1:11434/v1",
    api_key_env: "",
    doc: "https://ollama.com/",
    local: true,
    models: [
      {
        id: "qwen2.5-coder:7b",
        name: "Qwen 2.5 Coder 7B",
        context: 32768,
        output: 8192,
        tool_call: true,
        reasoning: false,
      },
      {
        id: "llama3.3:70b",
        name: "Llama 3.3 70B",
        context: 131072,
        output: 8192,
        tool_call: true,
        reasoning: false,
      },
      {
        id: "deepseek-r1:8b",
        name: "DeepSeek R1 8B",
        context: 65536,
        output: 8192,
        tool_call: true,
        reasoning: true,
      },
    ],
  },
  {
    id: "lmstudio",
    name: "LM Studio",
    tier: "local",
    auth_modes: ["local_auto"],
    wire: "openai_chat",
    base_url: "http://127.0.0.1:1234/v1",
    api_key_env: "",
    doc: "https://lmstudio.ai/",
    local: true,
    models: [
      {
        id: "local-model",
        name: "Local Loaded Model",
        context: 32768,
        output: 8192,
        tool_call: true,
        reasoning: false,
      },
    ],
  },
  {
    id: "llamacpp",
    name: "llama.cpp",
    tier: "local",
    auth_modes: ["local_auto"],
    wire: "openai_chat",
    base_url: "http://127.0.0.1:8080/v1",
    api_key_env: "",
    doc: "https://github.com/ggml-org/llama.cpp",
    local: true,
    models: [
      {
        id: "local-model",
        name: "Local GGUF Model",
        context: 32768,
        output: 8192,
        tool_call: true,
        reasoning: false,
      },
    ],
  },
  {
    id: "vllm",
    name: "vLLM",
    tier: "local",
    auth_modes: ["local_auto", "api_key"],
    wire: "openai_chat",
    base_url: "http://127.0.0.1:8000/v1",
    api_key_env: "",
    doc: "https://docs.vllm.ai/",
    local: true,
    models: [
      {
        id: "local-model",
        name: "Local vLLM Model",
        context: 32768,
        output: 8192,
        tool_call: true,
        reasoning: false,
      },
    ],
  },
];

// Known endpoints from crates/fcode-provider/src/presets.rs for providers
// that do not have an entry in POPULAR_SPECS.
const PRESET_ENDPOINTS = {
  cerebras: "https://api.cerebras.ai/v1",
  cohere: "https://api.cohere.com/compatibility/v1",
  "github-models": "https://models.inference.ai.azure.com",
  huggingface: "https://router.huggingface.co/v1",
  perplexity: "https://api.perplexity.ai",
};

const CUSTOM_PRESET = {
  id: "custom",
  name: "Custom Endpoint",
  tier: "custom",
  auth_modes: ["api_key", "local_auto"],
  wire: "openai_chat",
  base_url: "",
  api_key_env: "",
  doc: "",
  local: false,
  models: [
    {
      id: "your-model",
      name: "Custom Model",
      context: 128000,
      output: 8192,
      tool_call: true,
      reasoning: false,
    },
  ],
};

function parseArgs(argv) {
  const args = {
    input: "",
    output: DEFAULT_OUTPUT,
    check: false,
    limitModels: 12,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const next = () => {
      const value = argv[index + 1];
      if (value === undefined) {
        throw new Error(`${flag} requires a value`);
      }
      index += 1;
      return value;
    };
    if (flag === "--input") {
      args.input = next();
    } else if (flag === "--output") {
      args.output = next();
    } else if (flag === "--limit-models") {
      const raw = next();
      const parsed = Number.parseInt(raw, 10);
      if (!Number.isFinite(parsed) || parsed < 1 || String(parsed) !== raw.trim()) {
        throw new Error("--limit-models requires a positive integer");
      }
      args.limitModels = parsed;
    } else if (flag === "--check") {
      args.check = true;
    } else if (flag === "--help" || flag === "-h") {
      console.log(
        "usage: node scripts/sync-models-dev.mjs [--input <PATH>] [--output <PATH>] [--check] [--limit-models <N>]",
      );
      process.exit(0);
    } else {
      throw new Error(`unknown option: ${flag}`);
    }
  }
  return args;
}

function containsForbidden(text) {
  const lower = String(text ?? "").toLowerCase();
  return FORBIDDEN_TOKENS.some((token) => lower.includes(token));
}

function toU64(value, field = "integer") {
  if (value === undefined || value === null || value === "") {
    return 0;
  }
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (trimmed === "") return 0;
    if (/^[+-]?\d+$/.test(trimmed)) {
      const parsed = BigInt(trimmed);
      if (parsed <= 0n) return 0;
      if (parsed > BigInt(Number.MAX_SAFE_INTEGER)) {
        throw new Error(
          `${field} value ${trimmed} is outside the safe integer range`,
        );
      }
      return Number(parsed);
    }
  }
  const number = Number(value);
  if (!Number.isFinite(number) || number <= 0) {
    return 0;
  }
  const truncated = Math.trunc(number);
  if (!Number.isSafeInteger(truncated)) {
    throw new Error(
      `${field} value ${String(value)} is outside the safe integer range`,
    );
  }
  return truncated;
}

function toBool(value) {
  return value === true || value === "true";
}

function deriveApiKeyEnv(id) {
  const normalized = String(id)
    .toUpperCase()
    .replace(/[^A-Z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  return normalized ? `${normalized}_API_KEY` : "";
}

function inferWire(id, raw) {
  if (typeof raw.wire === "string" && raw.wire.trim() !== "") {
    return raw.wire.trim();
  }
  const npm = typeof raw.npm === "string" ? raw.npm.toLowerCase() : "";
  const lower = id.toLowerCase();
  if (id === "google-vertex" || id === "google-vertex-anthropic") {
    return id === "google-vertex" ? "vertex" : "anthropic_messages";
  }
  if (id === "amazon-bedrock") return "bedrock";
  if (id === "azure-openai" || id === "azure-cognitive-services") return "azure";
  if (id === "ollama") return "ollama";
  if (lower.includes("anthropic") || npm.includes("anthropic")) {
    return "anthropic_messages";
  }
  if (npm.includes("google") || npm.includes("gemini")) {
    return "gemini_native";
  }
  if (npm === "@ai-sdk/openai") {
    return "openai_responses";
  }
  return "openai_chat";
}

function normalizeAuthModes(raw) {
  if (Array.isArray(raw.auth_modes)) {
    const modes = raw.auth_modes.filter((mode) => typeof mode === "string" && mode);
    if (modes.length > 0) return modes;
  }
  return ["api_key"];
}

function normalizeModel(rawModel, fallbackId) {
  if (!rawModel || typeof rawModel !== "object" || Array.isArray(rawModel)) {
    return null;
  }
  const id = String(rawModel.id ?? fallbackId ?? "").trim();
  if (!id) return null;
  const name = String(rawModel.name ?? id).trim() || id;
  if (containsForbidden(id) || containsForbidden(name)) return null;
  const limit =
    rawModel.limit && typeof rawModel.limit === "object" ? rawModel.limit : {};
  const tool =
    rawModel.tool && typeof rawModel.tool === "object" ? rawModel.tool : {};
  return {
    id,
    name,
    context: toU64(limit.context ?? rawModel.context ?? 0, `context for model \`${id}\``),
    output: toU64(limit.output ?? rawModel.output ?? 0, `output for model \`${id}\``),
    tool_call: toBool(rawModel.tool_call ?? tool.call ?? false),
    reasoning: toBool(rawModel.reasoning ?? false),
  };
}

function collectModels(rawModels, limitModels) {
  const out = [];
  if (Array.isArray(rawModels)) {
    for (const entry of rawModels) {
      const model = normalizeModel(entry, "");
      if (model) out.push(model);
    }
  } else if (rawModels && typeof rawModels === "object") {
    for (const [key, entry] of Object.entries(rawModels)) {
      const model = normalizeModel(entry, key);
      if (model) out.push(model);
    }
  }
  return out.slice(0, limitModels);
}

function providerIsForbidden(provider) {
  for (const field of ["id", "name", "base_url", "api_key_env", "doc"]) {
    if (containsForbidden(provider[field])) return true;
  }
  return false;
}

function catalogContainsForbidden(catalog) {
  return catalog.providers.some(
    (provider) =>
      providerIsForbidden(provider) ||
      (Array.isArray(provider.auth_modes) &&
        provider.auth_modes.some((mode) => containsForbidden(mode))) ||
      containsForbidden(provider.wire) ||
      provider.models.some(
        (model) => containsForbidden(model.id) || containsForbidden(model.name),
      ),
  );
}

function normalizeFullCatalogProvider(raw, limitModels) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const id = String(raw.id ?? "").trim();
  if (!id) return null;
  const tier =
    typeof raw.tier === "string" && raw.tier.trim() ? raw.tier.trim() : "cloud";
  if (!SUPPORTED_TIERS.has(tier)) {
    throw new Error(`unsupported tier \`${tier}\` for provider \`${id}\``);
  }
  const provider = {
    id,
    name: String(raw.name ?? id).trim() || id,
    tier,
    auth_modes: normalizeAuthModes(raw),
    wire: typeof raw.wire === "string" && raw.wire.trim() ? raw.wire.trim() : inferWire(id, raw),
    base_url: String(raw.base_url ?? raw.api ?? "").trim(),
    api_key_env: String(raw.api_key_env ?? "").trim(),
    doc: String(raw.doc ?? "").trim(),
    local: toBool(raw.local),
    models: collectModels(raw.models, limitModels),
  };
  if (providerIsForbidden(provider)) return null;
  if (provider.models.length === 0) return null;
  return provider;
}

function normalizeRawProvider(rawId, raw, limitModels) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const id = String(raw.id ?? rawId ?? "").trim();
  if (!id) return null;
  const spec = POPULAR_SPECS[id] ?? null;
  const provider = {
    id,
    name: spec?.name ?? (String(raw.name ?? id).trim() || id),
    tier: spec
      ? "popular"
      : LOCAL_ORDER.includes(id)
        ? "local"
        : GATEWAY_IDS.has(id)
          ? "gateway"
          : "cloud",
    auth_modes: spec ? [...spec.auth_modes] : normalizeAuthModes(raw),
    wire: spec ? spec.wire : inferWire(id, raw),
    base_url: spec
      ? spec.base_url
      : String(raw.api ?? "").trim() ||
        String(raw.base_url ?? "").trim() ||
        PRESET_ENDPOINTS[id] ||
        "",
    api_key_env: spec
      ? spec.api_key_env
      : Array.isArray(raw.env) && typeof raw.env[0] === "string" && raw.env[0].trim()
        ? raw.env[0].trim()
        : String(raw.api_key_env ?? "").trim() || deriveApiKeyEnv(id),
    doc: spec ? spec.doc : String(raw.doc ?? "").trim(),
    local: LOCAL_ORDER.includes(id),
    models: collectModels(raw.models, limitModels),
  };
  if (providerIsForbidden(provider)) return null;
  if (provider.models.length === 0) return null;
  return provider;
}

function normalizeCatalog(value, limitModels) {
  const providers = new Map();
  const isFullCatalog =
    value &&
    typeof value === "object" &&
    !Array.isArray(value) &&
    Array.isArray(value.providers);

  if (isFullCatalog) {
    for (const entry of value.providers) {
      const provider = normalizeFullCatalogProvider(entry, limitModels);
      if (provider) providers.set(provider.id, provider);
    }
  } else if (value && typeof value === "object" && !Array.isArray(value)) {
    const hasGemini = Object.hasOwn(value, "gemini");
    const hasAz = Object.hasOwn(value, "azure-openai");
    const hasFireworks = Object.hasOwn(value, "fireworks");
    const hasTogether = Object.hasOwn(value, "together");
    for (const [key, entry] of Object.entries(value)) {
      if (!entry || typeof entry !== "object" || Array.isArray(entry)) continue;
      const declared = String(entry.id ?? key).trim();
      let id = declared;
      if (declared === "google") {
        if (hasGemini) continue;
        id = "gemini";
      } else if (declared === "azure") {
        if (hasAz) continue;
        id = "azure-openai";
      } else if (declared === "fireworks-ai") {
        if (hasFireworks) continue;
        id = "fireworks";
      } else if (declared === "togetherai") {
        if (hasTogether) continue;
        id = "together";
      }
      const provider = normalizeRawProvider(id, { ...entry, id }, limitModels);
      if (provider && !providers.has(provider.id)) {
        providers.set(provider.id, provider);
      }
    }
  } else {
    throw new Error("input must be a models.dev object or FullCatalog document");
  }

  if (providers.size === 0) {
    throw new Error("input contains no accepted provider entries");
  }

  for (const preset of LOCAL_PRESETS) {
    providers.set(preset.id, {
      ...preset,
      auth_modes: [...preset.auth_modes],
      models: preset.models.map((model) => ({ ...model })),
    });
  }
  providers.set(CUSTOM_PRESET.id, {
    ...CUSTOM_PRESET,
    auth_modes: [...CUSTOM_PRESET.auth_modes],
    models: CUSTOM_PRESET.models.map((model) => ({ ...model })),
  });

  const list = [...providers.values()];
  list.sort(compareProviders);
  return {
    version: 1,
    provider_count: list.length,
    providers: list,
  };
}

function tierRank(tier) {
  if (tier === "popular") return 0;
  if (tier === "local") return 1;
  if (tier === "cloud" || tier === "gateway") return 2;
  if (tier === "custom") return 3;
  return 2;
}

function compareProviders(left, right) {
  const rankDiff = tierRank(left.tier) - tierRank(right.tier);
  if (rankDiff !== 0) return rankDiff;
  const leftRank = tierRank(left.tier);
  if (leftRank === 0) {
    const li = POPULAR_ORDER.indexOf(left.id);
    const ri = POPULAR_ORDER.indexOf(right.id);
    const ln = li === -1 ? Number.MAX_SAFE_INTEGER : li;
    const rn = ri === -1 ? Number.MAX_SAFE_INTEGER : ri;
    if (ln !== rn) return ln - rn;
  } else if (leftRank === 1) {
    const li = LOCAL_ORDER.indexOf(left.id);
    const ri = LOCAL_ORDER.indexOf(right.id);
    const ln = li === -1 ? Number.MAX_SAFE_INTEGER : li;
    const rn = ri === -1 ? Number.MAX_SAFE_INTEGER : ri;
    if (ln !== rn) return ln - rn;
  }
  if (left.id < right.id) return -1;
  if (left.id > right.id) return 1;
  return 0;
}

function buildCatalog(value, limitModels) {
  const catalog = normalizeCatalog(value, limitModels);
  if (catalogContainsForbidden(catalog)) {
    throw new Error("generated catalog still contains a forbidden token");
  }
  const serialized = JSON.stringify(catalog);
  return { catalog, serialized };
}

async function loadInput(args) {
  if (args.input) {
    return readFileSync(args.input, "utf8");
  }
  const response = await fetch(DEFAULT_INPUT_URL, {
    headers: { accept: "application/json" },
    redirect: "error",
  });
  if (!response.ok) {
    throw new Error(`models.dev returned HTTP ${response.status}`);
  }
  return response.text();
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const rawText = await loadInput(args);
  let parsed;
  try {
    parsed = JSON.parse(rawText);
  } catch (error) {
    throw new Error(`invalid JSON input: ${error.message}`);
  }
  const { catalog, serialized } = buildCatalog(parsed, args.limitModels);
  const modelCount = catalog.providers.reduce(
    (total, provider) => total + provider.models.length,
    0,
  );

  if (args.check) {
    let current = "";
    try {
      current = readFileSync(args.output, "utf8");
    } catch {
      current = "";
    }
    if (current !== serialized) {
      console.error(`catalog out of date: ${args.output}`);
      process.exit(1);
    }
    console.log(
      `catalog up to date: ${catalog.provider_count} providers (${modelCount} models)`,
    );
    return;
  }

  mkdirSync(dirname(args.output), { recursive: true });
  writeFileSync(args.output, serialized);
  console.log(
    `synced ${catalog.provider_count} providers (${modelCount} models) into ${args.output}`,
  );
}

main().catch((error) => {
  console.error(`sync-models-dev: ${error.message}`);
  process.exit(1);
});
