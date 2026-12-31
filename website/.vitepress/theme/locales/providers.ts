// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import type { Locale } from './index'

export interface ProviderCatalogCopy {
  searchLabel: string
  searchPlaceholder: string
  tierFilterLabel: string
  capabilityFilterLabel: string
  clearFilters: string
  summary: string
  emptyTitle: string
  emptyHint: string
  supported: string
  unsupported: string
  zeroKey: string
  configurationRequired: string
  adcNote: string
  modelsLabel: string
  contextLabel: string
  outputLabel: string
  toolCall: string
  reasoning: string
  copyCommand: string
  copied: string
  copyFailed: string
  copyAria: string
  docs: string
  externalNewTab: string
  showAllModels: string
  showFewerModels: string
  remaining: string
  loadMore: string
  showAll: string
  tiers: Record<string, string>
  tierAll: string
  capabilities: {
    supported: string
    local: string
    toolCall: string
    reasoning: string
  }
  reasons: Record<string, string>
}

const REASON_BEDROCK =
  'Bedrock wire dialect is not implemented in native Rust; use a Bedrock-compatible OpenAI gateway'
const REASON_AZURE =
  'Azure deployment wire dialect is not implemented; use an Azure OpenAI-compatible gateway'
const REASON_VERTEX_ANTHROPIC =
  'Vertex Anthropic rawPredict requires provider-specific OAuth; use Gemini-native Vertex models or a gateway'
const REASON_ENDPOINT =
  'Provider endpoint URL is not declared; configure it in Advanced settings'
const REASON_ENDPOINT_TEMPLATE =
  'Provider endpoint URL needs a concrete HTTP(S) value; pass --base-url with the resolved URL when connecting'
const REASON_ID_CHARS =
  "Provider ID contains unsupported characters (for example '.'); the connect command allows only lowercase letters, digits, and underscores or hyphens"
const REASON_UNKNOWN = 'Unknown wire protocol label'

export const PROVIDERS_COPY: Record<Locale, ProviderCatalogCopy> = {
  en: {
    searchLabel: 'Search providers and models',
    searchPlaceholder: 'Search provider, env var, or model',
    tierFilterLabel: 'Filter providers by tier',
    capabilityFilterLabel: 'Filter providers by capability',
    clearFilters: 'Clear filters',
    summary: 'Showing {shown} of {total} providers · {models} models',
    emptyTitle: 'No providers match these filters.',
    emptyHint: 'Try a different search or clear the filters.',
    supported: 'Supported in Rust',
    unsupported: 'Unsupported',
    zeroKey: 'zero key',
    configurationRequired: 'configuration required',
    adcNote: 'Google Cloud ADC (no API key)',
    modelsLabel: 'Models',
    contextLabel: 'context',
    outputLabel: 'output',
    toolCall: 'Tool call',
    reasoning: 'Reasoning',
    copyCommand: 'Copy command',
    copied: 'Copied',
    copyFailed: 'Copy failed, copy the command manually',
    copyAria: 'Copy connect command for {provider}',
    docs: 'Docs',
    externalNewTab: 'opens in a new tab',
    showAllModels: 'Show all {count} models',
    showFewerModels: 'Show fewer models',
    remaining: '{count} more providers match.',
    loadMore: 'Load more',
    showAll: 'Show all {count}',
    tiers: {
      popular: 'Popular',
      local: 'Local',
      cloud: 'Cloud',
      gateway: 'Gateway',
      custom: 'Custom',
    },
    tierAll: 'All',
    capabilities: {
      supported: 'Supported in Rust',
      local: 'Local / zero key',
      toolCall: 'Tool call',
      reasoning: 'Reasoning',
    },
    reasons: {
      [REASON_BEDROCK]: REASON_BEDROCK,
      [REASON_AZURE]: REASON_AZURE,
      [REASON_VERTEX_ANTHROPIC]: REASON_VERTEX_ANTHROPIC,
      [REASON_ENDPOINT]: REASON_ENDPOINT,
      [REASON_ENDPOINT_TEMPLATE]: REASON_ENDPOINT_TEMPLATE,
      [REASON_ID_CHARS]: REASON_ID_CHARS,
      [REASON_UNKNOWN]: REASON_UNKNOWN,
    },
  },
  tr: {
    searchLabel: 'Sağlayıcı ve model ara',
    searchPlaceholder: 'Sağlayıcı, ortam değişkeni veya model ara',
    tierFilterLabel: 'Sağlayıcıları katmana göre filtrele',
    capabilityFilterLabel: 'Sağlayıcıları yeteneklere göre filtrele',
    clearFilters: 'Filtreleri temizle',
    summary: '{shown} / {total} sağlayıcı gösteriliyor · {models} model',
    emptyTitle: 'Bu filtrelerle eşleşen sağlayıcı yok.',
    emptyHint: 'Farklı bir arama dene ya da filtreleri temizle.',
    supported: 'Rust ile desteklenir',
    unsupported: 'Desteklenmiyor',
    zeroKey: 'anahtarsız',
    configurationRequired: 'yapılandırma gerekli',
    adcNote: 'Google Cloud ADC (API anahtarı yok)',
    modelsLabel: 'Modeller',
    contextLabel: 'bağlam',
    outputLabel: 'çıktı',
    toolCall: 'Araç çağrısı',
    reasoning: 'Akıl yürütme',
    copyCommand: 'Komutu kopyala',
    copied: 'Kopyalandı',
    copyFailed: 'Kopyalama başarısız, komutu elle kopyala',
    copyAria: '{provider} bağlantı komutunu kopyala',
    docs: 'Belgeler',
    externalNewTab: 'yeni sekmede açılır',
    showAllModels: '{count} modelin tümünü göster',
    showFewerModels: 'Daha az model göster',
    remaining: '{count} sağlayıcı daha eşleşiyor.',
    loadMore: 'Daha fazla göster',
    showAll: 'Tümünü göster ({count})',
    tiers: {
      popular: 'Popüler',
      local: 'Yerel',
      cloud: 'Bulut',
      gateway: 'Ağ geçidi',
      custom: 'Özel',
    },
    tierAll: 'Tümü',
    capabilities: {
      supported: 'Rust ile desteklenir',
      local: 'Yerel / anahtarsız',
      toolCall: 'Araç çağrısı',
      reasoning: 'Akıl yürütme',
    },
    reasons: {
      [REASON_BEDROCK]:
        'Bedrock wire lehçesi yerel Rust ile uygulanmadı; Bedrock uyumlu bir OpenAI ağ geçidi kullan',
      [REASON_AZURE]:
        'Azure dağıtım wire lehçesi uygulanmadı; Azure OpenAI uyumlu bir ağ geçidi kullan',
      [REASON_VERTEX_ANTHROPIC]:
        'Vertex Anthropic rawPredict sağlayıcıya özel OAuth gerektirir; Gemini yerel Vertex modellerini ya da bir ağ geçidi kullan',
      [REASON_ENDPOINT]:
        "Sağlayıcı uç nokta URL'si tanımlı değil; Gelişmiş ayarlarda yapılandır",
      [REASON_ENDPOINT_TEMPLATE]:
        "Sağlayıcı uç nokta URL'si somut bir HTTP(S) değeri gerektirir; bağlanırken --base-url ile çözümlenmiş URL'yi ver",
      [REASON_ID_CHARS]:
        "Sağlayıcı kimliği desteklenmeyen karakterler içeriyor (örneğin '.'); connect komutu yalnızca küçük harf, rakam, alt çizgi ve tire kabul eder",
      [REASON_UNKNOWN]: 'Bilinmeyen wire protokolü etiketi',
    },
  },
}

export function formatProviderCopy(
  template: string,
  values: Record<string, string | number>,
): string {
  return template.replace(/\{(\w+)\}/g, (match, key: string) =>
    key in values ? String(values[key]) : match,
  )
}
