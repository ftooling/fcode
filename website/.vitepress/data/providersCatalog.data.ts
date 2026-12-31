// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { defineLoader } from 'vitepress'

export interface CatalogModel {
  id: string
  name: string
  context: number
  output: number
  toolCall: boolean
  reasoning: boolean
}

export interface CatalogProvider {
  id: string
  name: string
  tier: string
  wire: string
  apiKeyEnv: string
  doc: string
  local: boolean
  supported: boolean
  unsupportedReason: string | null
  modelCount: number
  models: CatalogModel[]
}

export interface ProvidersCatalogData {
  providerCount: number
  modelCount: number
  providers: CatalogProvider[]
}

interface RawCatalogModel {
  id: string
  name: string
  context: number
  output: number
  tool_call: boolean
  reasoning: boolean
}

interface RawCatalogProvider {
  id: string
  name: string
  tier: string
  wire: string
  base_url: string
  api_key_env: string
  doc: string
  local: boolean
  models: RawCatalogModel[]
}

interface RawCatalog {
  version: number
  provider_count: number
  providers: RawCatalogProvider[]
}

const CATALOG_URL = new URL(
  '../../../crates/fcode-provider/src/catalog_data.json',
  import.meta.url,
)
const CATALOG_PATH = fileURLToPath(CATALOG_URL)
const WATCH_PATH = '../../../crates/fcode-provider/src/catalog_data.json'
const PRESETS_URL = new URL(
  '../../../crates/fcode-provider/src/presets.rs',
  import.meta.url,
)
const PRESETS_PATH = fileURLToPath(PRESETS_URL)
const PRESETS_WATCH_PATH = '../../../crates/fcode-provider/src/presets.rs'

function loadPresetApiKeyEnvs(): Map<string, string> {
  const source = readFileSync(PRESETS_PATH, 'utf8')
  const envs = new Map<string, string>()
  for (const match of source.matchAll(/ProviderPreset\s*\{([^}]*)\}/g)) {
    const body = match[1]
    const id = /\bid:\s*"([^"]+)"/.exec(body)?.[1]
    const env = /\bapi_key_env:\s*"([^"]*)"/.exec(body)?.[1]
    if (id && env !== undefined) envs.set(id, env)
  }
  return envs
}

const SUPPORTED_WIRES = new Set([
  'openai_chat',
  'openai_responses',
  'anthropic_messages',
  'gemini_native',
  'ollama',
  'vertex',
])

function supportsModel(provider: RawCatalogProvider, modelId: string): boolean {
  if (provider.id === 'google-vertex') {
    const lower = modelId.toLowerCase()
    return (
      lower.startsWith('gemini') &&
      !lower.includes('image') &&
      !lower.includes('tts') &&
      !lower.includes('embedding') &&
      !lower.includes('lyria')
    )
  }
  if (provider.wire === 'vertex') {
    return modelId.toLowerCase().startsWith('gemini')
  }
  return true
}

const CONNECT_ID_PATTERN = /^[a-z0-9_-]{1,48}$/
const TEMPLATE_URL_PATTERN = /\$\{[^}]+\}/
const HTTP_URL_PATTERN = /^https?:\/\//

function unsupportedReason(provider: RawCatalogProvider): string | null {
  if (provider.wire === 'bedrock') {
    return 'Bedrock wire dialect is not implemented in native Rust; use a Bedrock-compatible OpenAI gateway'
  }
  if (provider.wire === 'azure') {
    return 'Azure deployment wire dialect is not implemented; use an Azure OpenAI-compatible gateway'
  }
  if (!SUPPORTED_WIRES.has(provider.wire)) {
    return 'Unknown wire protocol label'
  }
  if (provider.id === 'google-vertex-anthropic') {
    return 'Vertex Anthropic rawPredict requires provider-specific OAuth; use Gemini-native Vertex models or a gateway'
  }
  if (!CONNECT_ID_PATTERN.test(provider.id)) {
    return "Provider ID contains unsupported characters (for example '.'); the connect command allows only lowercase letters, digits, and underscores or hyphens"
  }
  const baseUrl = (provider.base_url ?? '').trim()
  if (provider.id !== 'google-vertex' && baseUrl === '') {
    return 'Provider endpoint URL is not declared; configure it in Advanced settings'
  }
  if (
    baseUrl !== '' &&
    (TEMPLATE_URL_PATTERN.test(baseUrl) || !HTTP_URL_PATTERN.test(baseUrl))
  ) {
    return 'Provider endpoint URL needs a concrete HTTP(S) value; pass --base-url with the resolved URL when connecting'
  }
  return null
}

function loadCatalog(): ProvidersCatalogData {
  const raw = JSON.parse(readFileSync(CATALOG_PATH, 'utf8')) as RawCatalog
  const presetEnvs = loadPresetApiKeyEnvs()
  const providers = raw.providers.map((provider): CatalogProvider => {
    const reason = unsupportedReason(provider)
    const presetEnv = presetEnvs.get(provider.id)
    const apiKeyEnv = presetEnv !== undefined ? presetEnv : (provider.api_key_env ?? '')
    const models = (provider.models ?? [])
      .filter((model) => supportsModel(provider, model.id))
      .map(
        (model): CatalogModel => ({
          id: model.id,
          name: model.name || model.id,
          context: model.context ?? 0,
          output: model.output ?? 0,
          toolCall: Boolean(model.tool_call),
          reasoning: Boolean(model.reasoning),
        }),
      )
    return {
      id: provider.id,
      name: provider.name || provider.id,
      tier: provider.tier,
      wire: provider.wire,
      apiKeyEnv,
      doc: provider.doc ?? '',
      local: Boolean(provider.local),
      supported: reason === null,
      unsupportedReason: reason,
      modelCount: models.length,
      models,
    }
  })
  return {
    providerCount: providers.length,
    modelCount: providers.reduce((total, provider) => total + provider.modelCount, 0),
    providers,
  }
}

export default defineLoader({
  watch: [WATCH_PATH, PRESETS_WATCH_PATH],
  load(): ProvidersCatalogData {
    return loadCatalog()
  },
})

declare const data: ProvidersCatalogData
export { data }
