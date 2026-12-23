<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref } from 'vue'
import { withBase } from 'vitepress'

type TabId = 'desktop' | 'swarm' | 'tui' | 'verticals'

interface Step {
  command: string
  output: string[]
  note: string
}

interface Shot {
  src: string
  alt: string
  caption: string
  width: number
  height: number
}

interface LinkItem {
  label: string
  href: string
  external?: boolean
}

interface ShowcaseTab {
  id: TabId
  label: string
  product: string
  role: string
  status: string
  accentName: string
  accentHex: string
  title: string
  meta: string
  summary: string
  steps: Step[]
  shotsLabel: string
  shots: Shot[]
  links: LinkItem[]
}

const tabs: ShowcaseTab[] = [
  {
    id: 'desktop',
    label: 'Desktop',
    product: 'fcode',
    role: 'Tauri v2 desktop workspace',
    status: 'v1.0.6 · shipped',
    accentName: 'Signal Red',
    accentHex: '#E5484D',
    title: 'fcode / desktop',
    meta: 'Tauri v2 · loopback daemon',
    summary:
      'One AppShell over the same event-sourced daemon: transcript, diff, swarm, memory, schedules, MCP, Notes, and vertical workbench panels.',
    steps: [
      {
        command: 'fcode --version',
        output: ['fcode 1.0.6'],
        note: 'Release binary with baked short commit SHA; Rust 1.90+ build.',
      },
      {
        command: 'fcode doctor --redact',
        output: [
          'creds: env + ~/.config/fcode/secrets.env (mode 600)',
          'daemon: http://127.0.0.1:8899',
          'siblings: fcode-daemon fcode-tui fcode-mcp',
        ],
        note: 'Checks the data dir, daemon, credentials, and sibling binaries with paths redacted.',
      },
      {
        command: '/notes',
        output: [
          'inspector: Notes (SQLite session_notes, schema v5)',
          'export: Markdown transcript + notes',
        ],
        note: 'v1.0.6 per-session notes stay local to the SQLite journal.',
      },
    ],
    shotsLabel: 'Real v1.0.6 captures from the repository',
    shots: [
      {
        src: '/demo/desktop-dark.png',
        alt: 'fcode Tauri v2 desktop app in dark theme showing a session workspace with tool cards and diff inspector.',
        caption: 'Tauri v2 desktop: sessions, tools, diff review, journal replay.',
        width: 1440,
        height: 900,
      },
      {
        src: '/demo/desktop-light.png',
        alt: 'fcode Tauri v2 desktop app in Bone Light theme showing the same session with a light surface palette.',
        caption: 'Bone Light theme: same daemon state, flat hairline surfaces.',
        width: 1440,
        height: 900,
      },
    ],
    links: [
      { label: 'Getting started', href: withBase('/getting-started') },
      { label: 'Desktop guide', href: withBase('/desktop') },
      { label: 'GitHub', href: 'https://github.com/ftooling/fcode', external: true },
    ],
  },
  {
    id: 'swarm',
    label: 'Swarm',
    product: 'fcode',
    role: 'Native /swarm orchestration',
    status: 'v1.0.6 · shipped',
    accentName: 'Signal Red',
    accentHex: '#E5484D',
    title: 'fcode / swarm',
    meta: 'planner · critic · worktrees',
    summary:
      'The built-in /swarm runs planner and critic as real engine sessions. Workers edit isolated git worktrees with a logical file-lock conflict bus and critic veto.',
    steps: [
      {
        command: 'fcode swarm --cwd ~/repo --parallel 2 "Add a health-check endpoint and verify it"',
        output: [
          'journal: RunStarted, PlanProposed, CriticReviewed, RunCompleted',
          'workers: isolated worktrees, critic veto before spawn',
          'paths: declared file locks collide on normalized relative paths',
        ],
        note: 'No automatic merge or PR creation; dirty worktrees stay for review.',
      },
      {
        command: 'fcode tree',
        output: ['managed worktrees: fcode/<run>-<role>-<index>', 'branches: isolated per worker'],
        note: 'gix reads repository and worktree state; complex writes stay on git.',
      },
    ],
    shotsLabel: 'Real v1.0.6 capture',
    shots: [
      {
        src: '/demo/desktop-swarm.png',
        alt: 'fcode desktop app showing a native swarm run with planner, critic, worker agents, and journal events.',
        caption: 'Native /swarm: agent tree, file locks, critic review.',
        width: 1440,
        height: 900,
      },
    ],
    links: [
      { label: 'Swarm docs', href: withBase('/swarm') },
      { label: 'GitHub', href: 'https://github.com/ftooling/fcode', external: true },
    ],
  },
  {
    id: 'tui',
    label: 'TUI',
    product: 'fcode',
    role: 'Ratatui terminal client',
    status: 'v1.0.6 · shipped',
    accentName: 'Signal Red',
    accentHex: '#E5484D',
    title: 'fcode / Ratatui TUI',
    meta: 'DECSET 2026 · HTTP + SSE',
    summary:
      'The Ratatui client speaks HTTP and SSE to the daemon and never owns a second history. Inline and fullscreen viewports emit DECSET 2026 synchronized output.',
    steps: [
      {
        command: 'fcode',
        output: [
          'session: shared daemon journal',
          'keys: Ctrl+P palette, Ctrl+T session tree, Ctrl+O diff review',
          'output: DECSET 2026 synchronized frames',
        ],
        note: 'Starts the daemon on demand and forwards --cwd.',
      },
      {
        command: '/note Handoff',
        output: ['note saved: SQLite session_notes', '/notes opens the session note overlay'],
        note: 'v1.0.6 notes mirror the Desktop Inspector.',
      },
    ],
    shotsLabel: 'Real v1.0.6 capture',
    shots: [
      {
        src: '/demo/tui-welcome.png',
        alt: 'fcode Ratatui TUI welcome screen in a 1200x720 terminal showing the session workspace and composer.',
        caption: 'Ratatui TUI: welcome screen, live daemon session.',
        width: 1200,
        height: 720,
      },
    ],
    links: [
      { label: 'CLI and TUI guide', href: withBase('/cli-tui') },
      { label: 'GitHub', href: 'https://github.com/ftooling/fcode', external: true },
    ],
  },
  {
    id: 'verticals',
    label: 'Vertical Packs',
    product: 'vertical-template',
    role: 'Manifest v2 + declarative panels',
    status: 'v1.0.6 · shipped',
    accentName: 'Steel Slate',
    accentHex: '#64748B',
    title: 'fcode / vertical packs',
    meta: 'bounded JSON · escaped host render',
    summary:
      'Vertical Pack manifest v2 adds [vertical], [[modes]], and host-rendered [[ui_panels]] across sidebar, inspector, topbar_badge, and workbench_tab. Panels return bounded schema_version=1 JSON (256 KiB cap, 15 second timeout).',
    steps: [
      {
        command: 'fcode plugins inspect example-vertical',
        output: [
          'manifest: fcode-plugin.toml v2',
          'modes: /example, /example-run',
          'panels: status_ledger, key_value, table, log_stream',
        ],
        note: 'Example pack lives at examples/plugins/example-vertical.',
      },
      {
        command: '/vertical example',
        output: [
          'mode: focus · permission: plan',
          'panels: escaped host templates, accent #E5484D',
          'MCP bridge inherits canonical session cwd',
        ],
        note: 'Per-session activation via POST /api/v1/sessions/{id}/vertical.',
      },
    ],
    shotsLabel: 'Real v1.0.6 captures',
    shots: [
      {
        src: '/demo/desktop-verticals.png',
        alt: 'fcode desktop app showing a Vertical Pack workbench with declarative release status, details, and checks table panels.',
        caption: 'Vertical Pack v2: topbar badge, sidebar, workbench table, inspector.',
        width: 1440,
        height: 900,
      },
      {
        src: '/demo/desktop-notes.png',
        alt: 'fcode desktop app showing the Inspector Notes tab with two saved SQLite session notes.',
        caption: 'Session Notes: SQLite session_notes in the Desktop Inspector.',
        width: 1440,
        height: 900,
      },
    ],
    links: [
      { label: 'Extension docs', href: withBase('/extensions') },
      { label: 'fsecurity', href: 'https://github.com/ftooling/fsecurity', external: true },
      { label: 'fmath', href: 'https://github.com/ftooling/fmath', external: true },
      { label: 'freverse', href: 'https://github.com/ftooling/freverse', external: true },
    ],
  },
]

const activeId = ref<TabId>('desktop')
const activeTab = computed(() => tabs.find((tab) => tab.id === activeId.value) ?? tabs[0])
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

function selectTab(id: TabId, focus = false): void {
  if (activeId.value !== id) {
    stopReplay()
    activeId.value = id
    visibleCount.value = activeTab.value.steps.length
    copiedKey.value = ''
  }
  if (focus) {
    void nextTick(() => {
      const index = tabs.findIndex((tab) => tab.id === id)
      tabButtons.value[index]?.focus()
    })
  }
}

function onTabKeydown(event: KeyboardEvent, index: number): void {
  const count = tabs.length
  let next = index
  if (event.key === 'ArrowRight') next = (index + 1) % count
  else if (event.key === 'ArrowLeft') next = (index - 1 + count) % count
  else if (event.key === 'Home') next = 0
  else if (event.key === 'End') next = count - 1
  else return
  event.preventDefault()
  selectTab(tabs[next].id, true)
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

onBeforeUnmount(() => {
  stopReplay()
  if (copyTimer) clearTimeout(copyTimer)
})
</script>

<template>
  <figure class="showcase" data-showcase :data-product="activeTab.product" aria-label="Product showcase">
    <div class="showcase-head">
      <div class="showcase-tabs" role="tablist" aria-label="Product showcase">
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
          :aria-controls="`showcase-panel-${tab.id}`"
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
          aria-label="Replay showcase sequence"
          :aria-busy="replaying ? 'true' : 'false'"
          @click="replay"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 8a5.5 5.5 0 1 0 1.7-4l-1.7-1.6V6h3.6L4.5 4.5A4 4 0 1 1 3.6 8" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" /></svg>
          <span>{{ replaying ? 'Replaying' : 'Replay' }}</span>
        </button>
        <button
          type="button"
          class="showcase-action showcase-copy"
          :class="{ 'is-copied': copiedKey === 'all' }"
          :aria-label="`Copy commands: ${activeTab.label}`"
          @click="copyActiveCommands"
        >
          <svg v-if="copiedKey === 'all'" viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.5l3 3 7-7" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" /></svg>
          <svg v-else viewBox="0 0 16 16" aria-hidden="true"><rect x="5.5" y="5.5" width="8" height="8" rx="1" fill="none" stroke="currentColor" stroke-width="1.3" /><path d="M10.5 5.5v-2a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2" fill="none" stroke="currentColor" stroke-width="1.3" /></svg>
          <span>{{ copiedKey === 'all' ? 'Copied' : 'Copy' }}</span>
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
                :aria-label="`Copy command: ${step.command}`"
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
          <span>Step {{ Math.min(visibleCount, activeTab.steps.length) }} / {{ activeTab.steps.length }}</span>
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
        <p class="showcase-source">Real v1.0.6 captures and documented engine facts. No mockup UI.</p>
        <div class="showcase-links">
          <a
            v-for="link in activeTab.links"
            :key="link.href + link.label"
            class="text-link"
            :href="link.href"
            :target="link.external ? '_blank' : undefined"
            :rel="link.external ? 'noopener noreferrer' : undefined"
          >
            {{ link.label }}
            <span v-if="link.external" class="sr-only">(opens in new tab)</span>
          </a>
        </div>
      </div>
    </div>

    <span class="sr-only" role="status" aria-live="polite">
      {{ copiedKey ? 'Copied' : replaying ? 'Replaying' : '' }}
    </span>
  </figure>
</template>
