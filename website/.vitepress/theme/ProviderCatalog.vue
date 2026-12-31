<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from 'vue'
import { useData } from 'vitepress'
import { data as catalog } from '../data/providersCatalog.data'
import type { CatalogProvider } from '../data/providersCatalog.data'
import type { Locale } from './locales'
import { formatProviderCopy, PROVIDERS_COPY } from './locales/providers'

const props = defineProps<{ locale?: Locale }>()
const { page } = useData()

const PAGE_SIZE = 24
const MODEL_PREVIEW = 4
const TIERS = ['all', 'popular', 'local', 'cloud', 'gateway'] as const

type TierFilter = (typeof TIERS)[number]
type CapabilityKey = 'supported' | 'local' | 'toolCall' | 'reasoning'

const resolvedLocale = computed<Locale>(
  () => props.locale ?? (page.value.relativePath?.startsWith('tr/') ? 'tr' : 'en'),
)
const copy = computed(() => PROVIDERS_COPY[resolvedLocale.value])

const query = ref('')
const activeTier = ref<TierFilter>('all')
const capabilities = reactive<Record<CapabilityKey, boolean>>({
  supported: false,
  local: false,
  toolCall: false,
  reasoning: false,
})
const limit = ref(PAGE_SIZE)
const expanded = reactive<Record<string, boolean>>({})
const copiedId = ref('')
const copyErrorId = ref('')
let copyTimer: ReturnType<typeof setTimeout> | undefined

const normalizedQuery = computed(() => query.value.trim().toLowerCase())

function providerMatchesQuery(provider: CatalogProvider, needle: string): boolean {
  if (!needle) return true
  if (
    provider.id.toLowerCase().includes(needle) ||
    provider.name.toLowerCase().includes(needle) ||
    provider.apiKeyEnv.toLowerCase().includes(needle)
  ) {
    return true
  }
  return provider.models.some(
    (model) =>
      model.id.toLowerCase().includes(needle) || model.name.toLowerCase().includes(needle),
  )
}

function providerHas(provider: CatalogProvider, key: 'toolCall' | 'reasoning'): boolean {
  return provider.models.some((model) => (key === 'toolCall' ? model.toolCall : model.reasoning))
}

function isLocalZeroKey(provider: CatalogProvider): boolean {
  return provider.local
}

const filteredProviders = computed(() => {
  const needle = normalizedQuery.value
  return catalog.providers.filter((provider) => {
    if (activeTier.value !== 'all' && provider.tier !== activeTier.value) return false
    if (capabilities.supported && !provider.supported) return false
    if (capabilities.local && !isLocalZeroKey(provider)) return false
    if (capabilities.toolCall && !providerHas(provider, 'toolCall')) return false
    if (capabilities.reasoning && !providerHas(provider, 'reasoning')) return false
    return providerMatchesQuery(provider, needle)
  })
})

const renderedProviders = computed(() => filteredProviders.value.slice(0, limit.value))
const filteredModelCount = computed(() =>
  filteredProviders.value.reduce((total, provider) => total + provider.modelCount, 0),
)

const summaryText = computed(() =>
  formatProviderCopy(copy.value.summary, {
    shown: renderedProviders.value.length,
    total: filteredProviders.value.length,
    models: filteredModelCount.value,
  }),
)

function tierLabel(tier: string): string {
  if (tier === 'all') return copy.value.tierAll
  return copy.value.tiers[tier] ?? tier
}

function reasonLabel(reason: string): string {
  return copy.value.reasons[reason] ?? reason
}

function keyLabel(provider: CatalogProvider): string {
  if (provider.id === 'google-vertex') return copy.value.adcNote
  if (provider.local) return copy.value.zeroKey
  if (provider.apiKeyEnv) return provider.apiKeyEnv
  return copy.value.configurationRequired
}

function modelPool(provider: CatalogProvider): CatalogProvider['models'] {
  const needle = normalizedQuery.value
  if (!needle) return provider.models
  const matched = provider.models.filter(
    (model) =>
      model.id.toLowerCase().includes(needle) || model.name.toLowerCase().includes(needle),
  )
  return matched.length > 0 ? matched : provider.models
}

function visibleModels(provider: CatalogProvider): CatalogProvider['models'] {
  const pool = modelPool(provider)
  if (expanded[provider.id]) return pool
  return pool.slice(0, MODEL_PREVIEW)
}

function hasMoreModels(provider: CatalogProvider): boolean {
  return modelPool(provider).length > MODEL_PREVIEW
}

function toggleModels(providerId: string): void {
  expanded[providerId] = !expanded[providerId]
}

function toggleCapability(key: CapabilityKey): void {
  capabilities[key] = !capabilities[key]
}

function resetFilters(): void {
  query.value = ''
  activeTier.value = 'all'
  capabilities.supported = false
  capabilities.local = false
  capabilities.toolCall = false
  capabilities.reasoning = false
  limit.value = PAGE_SIZE
  for (const id of Object.keys(expanded)) delete expanded[id]
}

function formatTokens(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '0'
  if (value >= 1_000_000) {
    const millions = value / 1_000_000
    return `${Number.isInteger(millions) ? millions : millions.toFixed(1)}M`
  }
  if (value >= 1_000) {
    const thousands = value / 1_000
    return `${Number.isInteger(thousands) ? thousands : thousands.toFixed(1)}K`
  }
  return String(value)
}

async function copyCommand(provider: CatalogProvider): Promise<void> {
  const command = `fcode providers connect ${provider.id}`
  copyErrorId.value = ''
  try {
    await navigator.clipboard.writeText(command)
    copiedId.value = provider.id
    if (copyTimer) clearTimeout(copyTimer)
    copyTimer = setTimeout(() => {
      copiedId.value = ''
    }, 2000)
  } catch {
    copiedId.value = ''
    copyErrorId.value = provider.id
  }
}

watch(
  [
    query,
    activeTier,
    () => capabilities.supported,
    () => capabilities.local,
    () => capabilities.toolCall,
    () => capabilities.reasoning,
  ],
  () => {
    limit.value = PAGE_SIZE
  },
)

onBeforeUnmount(() => {
  if (copyTimer) clearTimeout(copyTimer)
})
</script>

<template>
  <div class="provider-catalog" :data-locale="resolvedLocale" data-provider-catalog>
    <div class="pc-controls">
      <input
        v-model="query"
        class="pc-search"
        type="search"
        :aria-label="copy.searchLabel"
        :placeholder="copy.searchPlaceholder"
        autocomplete="off"
        spellcheck="false"
      />

      <div class="pc-filter-group" role="group" :aria-label="copy.tierFilterLabel">
        <button
          v-for="tier in TIERS"
          :key="tier"
          type="button"
          class="pc-pill"
          :class="{ 'is-active': activeTier === tier }"
          :aria-pressed="activeTier === tier"
          :data-tier-filter="tier"
          @click="activeTier = tier"
        >
          {{ tierLabel(tier) }}
        </button>
      </div>

      <div class="pc-filter-group" role="group" :aria-label="copy.capabilityFilterLabel">
        <button
          type="button"
          class="pc-pill pc-capability"
          :class="{ 'is-active': capabilities.supported }"
          :aria-pressed="capabilities.supported"
          data-capability="supported"
          @click="toggleCapability('supported')"
        >
          {{ copy.capabilities.supported }}
        </button>
        <button
          type="button"
          class="pc-pill pc-capability"
          :class="{ 'is-active': capabilities.local }"
          :aria-pressed="capabilities.local"
          data-capability="local"
          @click="toggleCapability('local')"
        >
          {{ copy.capabilities.local }}
        </button>
        <button
          type="button"
          class="pc-pill pc-capability"
          :class="{ 'is-active': capabilities.toolCall }"
          :aria-pressed="capabilities.toolCall"
          data-capability="toolCall"
          @click="toggleCapability('toolCall')"
        >
          {{ copy.capabilities.toolCall }}
        </button>
        <button
          type="button"
          class="pc-pill pc-capability"
          :class="{ 'is-active': capabilities.reasoning }"
          :aria-pressed="capabilities.reasoning"
          data-capability="reasoning"
          @click="toggleCapability('reasoning')"
        >
          {{ copy.capabilities.reasoning }}
        </button>
      </div>
    </div>

    <div class="pc-summary-row">
      <p class="pc-summary" role="status" aria-live="polite" data-catalog-summary>
        {{ summaryText }}
      </p>
      <button type="button" class="pc-clear" @click="resetFilters">
        {{ copy.clearFilters }}
      </button>
    </div>

    <div v-if="filteredProviders.length === 0" class="pc-empty">
      <p>{{ copy.emptyTitle }}</p>
      <p>{{ copy.emptyHint }}</p>
    </div>

    <div v-else class="pc-grid">
      <article
        v-for="provider in renderedProviders"
        :key="provider.id"
        class="pc-card"
        :data-provider="provider.id"
      >
        <header class="pc-card-head">
          <div class="pc-card-title-row">
            <span class="pc-provider-name">{{ provider.name }}</span>
            <span class="pc-badge pc-tier-badge">{{ tierLabel(provider.tier) }}</span>
          </div>
          <div class="pc-card-meta">
            <code class="pc-id">{{ provider.id }}</code>
            <span class="pc-badge pc-wire">{{ provider.wire }}</span>
          </div>
          <div class="pc-status-row">
            <span
              class="pc-badge"
              :class="provider.supported ? 'pc-supported' : 'pc-unsupported'"
            >
              {{ provider.supported ? copy.supported : copy.unsupported }}
            </span>
            <span class="pc-key">{{ keyLabel(provider) }}</span>
          </div>
        </header>

        <p v-if="!provider.supported && provider.unsupportedReason" class="pc-reason">
          {{ reasonLabel(provider.unsupportedReason) }}
        </p>

        <div v-if="provider.supported" class="pc-connect">
          <code class="pc-command">fcode providers connect {{ provider.id }}</code>
          <button
            type="button"
            class="pc-copy"
            :class="{ 'is-copied': copiedId === provider.id }"
            :aria-label="formatProviderCopy(copy.copyAria, { provider: provider.name })"
            :data-copy-provider="provider.id"
            @click="copyCommand(provider)"
          >
            {{ copiedId === provider.id ? copy.copied : copy.copyCommand }}
          </button>
          <p
            v-if="copyErrorId === provider.id"
            class="pc-copy-error"
            role="alert"
            data-copy-error
          >
            {{ copy.copyFailed }}
          </p>
        </div>

        <div class="pc-models-head">
          <span class="pc-models-label">{{ copy.modelsLabel }} ({{ provider.modelCount }})</span>
        </div>

        <ul class="pc-models">
          <li v-for="model in visibleModels(provider)" :key="model.id" class="pc-model">
            <div class="pc-model-main">
              <span class="pc-model-name">{{ model.name }}</span>
              <code class="pc-model-id">{{ model.id }}</code>
            </div>
            <div class="pc-model-meta">
              <span class="pc-token">{{ formatTokens(model.context) }} {{ copy.contextLabel }}</span>
              <span class="pc-token">{{ formatTokens(model.output) }} {{ copy.outputLabel }}</span>
              <span v-if="model.toolCall" class="pc-tag pc-tag-tool">{{ copy.toolCall }}</span>
              <span v-if="model.reasoning" class="pc-tag pc-tag-reason">{{ copy.reasoning }}</span>
            </div>
          </li>
        </ul>

        <button
          v-if="hasMoreModels(provider)"
          type="button"
          class="pc-more"
          :aria-expanded="expanded[provider.id] === true"
          @click="toggleModels(provider.id)"
        >
          {{
            expanded[provider.id]
              ? copy.showFewerModels
              : formatProviderCopy(copy.showAllModels, { count: modelPool(provider).length })
          }}
        </button>

        <footer v-if="provider.doc" class="pc-card-foot">
          <a
            class="pc-doc-link"
            :href="provider.doc"
            target="_blank"
            rel="noopener noreferrer"
          >
            {{ copy.docs }}<span class="sr-only"> ({{ copy.externalNewTab }})</span>
          </a>
        </footer>
      </article>
    </div>

    <div v-if="filteredProviders.length > renderedProviders.length" class="pc-actions">
      <p class="pc-remaining">
        {{ formatProviderCopy(copy.remaining, { count: filteredProviders.length - renderedProviders.length }) }}
      </p>
      <button type="button" class="pc-load" @click="limit += PAGE_SIZE">
        {{ copy.loadMore }}
      </button>
      <button type="button" class="pc-load pc-load-all" @click="limit = filteredProviders.length">
        {{ formatProviderCopy(copy.showAll, { count: filteredProviders.length }) }}
      </button>
    </div>
  </div>
</template>
