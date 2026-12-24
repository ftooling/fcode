<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { useData, withBase } from 'vitepress'
import { docsRoute, localeFromRelativePath, type Locale } from './locales'
import { SHOWCASE_COPY, type ShowcaseLink, type ShowcaseTabId } from './locales/showcase'

const props = defineProps<{ locale?: Locale }>()
const { page } = useData()
const locale = computed<Locale>(
  () => props.locale ?? localeFromRelativePath(page.value.relativePath),
)
const copy = computed(() => SHOWCASE_COPY[locale.value])
const tabs = computed(() => copy.value.tabs)

const activeId = ref<ShowcaseTabId>('desktop')
const activeTab = computed(() => tabs.value.find((tab) => tab.id === activeId.value) ?? tabs.value[0])
const visibleCount = ref(activeTab.value.steps.length)
const replaying = ref(false)
const copiedKey = ref('')
const tabButtons = ref<HTMLButtonElement[]>([])

let replayTimer: ReturnType<typeof setInterval> | undefined
let copyTimer: ReturnType<typeof setTimeout> | undefined

function setTabRef(el: unknown, index: number): void {
  if (el instanceof HTMLButtonElement) tabButtons.value[index] = el
}

function stopReplay(): void {
  if (replayTimer) {
    clearInterval(replayTimer)
    replayTimer = undefined
  }
  replaying.value = false
}

function prefersReducedMotion(): boolean {
  return (
    typeof window !== 'undefined' &&
    window.matchMedia?.('(prefers-reduced-motion: reduce)').matches === true
  )
}

function selectTab(id: ShowcaseTabId, focus = false): void {
  if (activeId.value !== id) {
    stopReplay()
    activeId.value = id
    visibleCount.value = activeTab.value.steps.length
    copiedKey.value = ''
  }
  if (focus) {
    void nextTick(() => {
      const index = tabs.value.findIndex((tab) => tab.id === id)
      tabButtons.value[index]?.focus()
    })
  }
}

function onTabKeydown(event: KeyboardEvent, index: number): void {
  const count = tabs.value.length
  let next = index
  if (event.key === 'ArrowRight') next = (index + 1) % count
  else if (event.key === 'ArrowLeft') next = (index - 1 + count) % count
  else if (event.key === 'Home') next = 0
  else if (event.key === 'End') next = count - 1
  else return
  event.preventDefault()
  selectTab(tabs.value[next].id, true)
}

function replay(): void {
  stopReplay()
  const total = activeTab.value.steps.length
  if (prefersReducedMotion() || total <= 1) {
    visibleCount.value = total
    return
  }
  visibleCount.value = 1
  replaying.value = true
  replayTimer = setInterval(() => {
    if (visibleCount.value >= total) {
      stopReplay()
      return
    }
    visibleCount.value += 1
    if (visibleCount.value >= total) stopReplay()
  }, 900)
}

async function copyText(key: string, text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text)
    copiedKey.value = key
    if (copyTimer) clearTimeout(copyTimer)
    copyTimer = setTimeout(() => {
      copiedKey.value = ''
    }, 2000)
  } catch {
    copiedKey.value = ''
  }
}

function copyActiveCommands(): void {
  void copyText('all', activeTab.value.steps.map((step) => step.command).join('\n'))
}

function copyStep(index: number, command: string): void {
  void copyText(`step-${index}`, command)
}

function shotSrc(src: string): string {
  return withBase(src)
}

function linkHref(link: ShowcaseLink): string {
  return link.path ? withBase(docsRoute(locale.value, link.path)) : (link.href ?? '#')
}

watch(tabs, () => {
  stopReplay()
  visibleCount.value = activeTab.value.steps.length
  copiedKey.value = ''
})

onBeforeUnmount(() => {
  stopReplay()
  if (copyTimer) clearTimeout(copyTimer)
})
</script>

<template>
  <figure class="showcase" data-showcase :data-product="activeTab.product" :aria-label="copy.ariaLabel">
    <div class="showcase-head">
      <div class="showcase-tabs" role="tablist" :aria-label="copy.tabsAriaLabel">
        <button
          v-for="(tab, index) in tabs"
          :id="`showcase-tab-${tab.id}`"
          :key="tab.id"
          :ref="(el) => setTabRef(el, index)"
          type="button"
          role="tab"
          class="showcase-tab"
          :class="{ 'is-active': tab.id === activeTab.id }"
          :aria-selected="tab.id === activeTab.id ? 'true' : 'false'"
          :aria-controls="tab.id === activeTab.id ? `showcase-panel-${tab.id}` : undefined"
          :tabindex="tab.id === activeTab.id ? 0 : -1"
          :data-showcase-tab="tab.id"
          @click="selectTab(tab.id)"
          @keydown="onTabKeydown($event, index)"
        >
          <span class="showcase-tab-dot" aria-hidden="true"></span>
          <span>{{ tab.label }}</span>
        </button>
      </div>
      <div class="showcase-controls">
        <button
          type="button"
          class="showcase-action showcase-replay"
          :aria-label="replaying ? copy.replaying : copy.replay"
          :aria-busy="replaying ? 'true' : 'false'"
          @click="replay"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 8a5.5 5.5 0 1 0 1.7-4l-1.7-1.6V6h3.6L4.5 4.5A4 4 0 1 1 3.6 8" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" /></svg>
          <span>{{ replaying ? copy.replaying : copy.replay }}</span>
        </button>
        <button
          type="button"
          class="showcase-action showcase-copy"
          :class="{ 'is-copied': copiedKey === 'all' }"
          :aria-label="`${copiedKey === 'all' ? copy.copied : copy.copy} ${activeTab.label}`"
          @click="copyActiveCommands"
        >
          <svg v-if="copiedKey === 'all'" viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.5l3 3 7-7" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" /></svg>
          <svg v-else viewBox="0 0 16 16" aria-hidden="true"><rect x="5.5" y="5.5" width="8" height="8" rx="1" fill="none" stroke="currentColor" stroke-width="1.3" /><path d="M10.5 5.5v-2a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2" fill="none" stroke="currentColor" stroke-width="1.3" /></svg>
          <span>{{ copiedKey === 'all' ? copy.copied : copy.copy }}</span>
        </button>
      </div>
    </div>

    <div
      :id="`showcase-panel-${activeTab.id}`"
      class="showcase-panel"
      role="tabpanel"
      :aria-labelledby="`showcase-tab-${activeTab.id}`"
      :data-showcase-panel="activeTab.id"
      tabindex="0"
    >
      <div class="showcase-meta">
        <div class="showcase-id">
          <img class="showcase-mark" :src="withBase('/fcode-mascot.svg')" width="40" height="40" alt="" decoding="async" />
          <strong class="showcase-name">{{ activeTab.label }}</strong>
          <span class="showcase-role">{{ activeTab.role }}</span>
        </div>
        <span class="showcase-status mono-label">{{ activeTab.status }}</span>
      </div>
      <p class="showcase-summary">{{ activeTab.summary }}</p>

      <div class="showcase-terminal">
        <div class="showcase-term-bar">
          <span class="terminal-title">{{ activeTab.title }}</span>
          <span class="terminal-meta">{{ activeTab.meta }}</span>
        </div>
        <div class="showcase-term-body" :data-visible-steps="visibleCount">
          <div
            v-for="(step, index) in activeTab.steps"
            v-show="index < visibleCount"
            :key="`${activeTab.id}-${index}`"
            class="showcase-step"
            :class="{ 'is-latest': index === Math.min(visibleCount, activeTab.steps.length) - 1 }"
            :data-step-index="index"
          >
            <div class="showcase-cmd-row">
              <code class="showcase-cmd"><span class="term-prompt" aria-hidden="true">$</span> {{ step.command }}</code>
              <button
                type="button"
                class="showcase-step-copy"
                :class="{ 'is-copied': copiedKey === `step-${index}` }"
                :aria-label="`${copy.stepCopyAriaPrefix} ${step.command}`"
                @click="copyStep(index, step.command)"
              >
                <svg v-if="copiedKey === `step-${index}`" viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.5l3 3 7-7" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" /></svg>
                <svg v-else viewBox="0 0 16 16" aria-hidden="true"><rect x="5.5" y="5.5" width="8" height="8" rx="1" fill="none" stroke="currentColor" stroke-width="1.3" /><path d="M10.5 5.5v-2a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2" fill="none" stroke="currentColor" stroke-width="1.3" /></svg>
              </button>
            </div>
            <pre class="showcase-output"><code><span v-for="(line, lineIndex) in step.output" :key="lineIndex" class="term-line term-out">{{ line }}</span></code></pre>
            <p class="showcase-note">{{ step.note }}</p>
          </div>
        </div>
        <div class="showcase-term-foot">
          <span>{{ copy.stepWord }} {{ Math.min(visibleCount, activeTab.steps.length) }} / {{ activeTab.steps.length }}</span>
          <span>{{ activeTab.accentName }} <code>{{ activeTab.accentHex }}</code></span>
        </div>
      </div>

      <div v-if="activeTab.shots.length" class="showcase-shots">
        <p class="mono-label">{{ activeTab.shotsLabel }}</p>
        <div class="showcase-shot-grid" :class="{ 'is-single': activeTab.shots.length === 1 }">
          <figure v-for="shot in activeTab.shots" :key="shot.src" class="showcase-shot">
            <img :src="shotSrc(shot.src)" :alt="shot.alt" :width="shot.width" :height="shot.height" decoding="async" />
            <figcaption>{{ shot.caption }}</figcaption>
          </figure>
        </div>
      </div>

      <div class="showcase-foot">
        <p class="showcase-source">{{ copy.sourceNote }}</p>
        <div class="showcase-links">
          <a
            v-for="link in activeTab.links"
            :key="(link.href ?? link.path ?? '') + link.label"
            class="text-link"
            :href="linkHref(link)"
            :target="link.external ? '_blank' : '_self'"
            :rel="link.external ? 'noopener noreferrer' : undefined"
          >
            {{ link.label }}
            <span v-if="link.external" class="sr-only">({{ copy.externalNewTab }})</span>
          </a>
        </div>
      </div>
    </div>

    <span class="sr-only" role="status" aria-live="polite">
      {{ copiedKey === 'all' ? `${copy.copied} ${activeTab.label}` : copiedKey ? copy.copied : replaying ? copy.replaying : '' }}
    </span>
  </figure>
</template>
