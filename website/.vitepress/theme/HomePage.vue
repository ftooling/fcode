<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useData, withBase } from 'vitepress'
import SiteFooter from './SiteFooter.vue'
import SiteHeader from './SiteHeader.vue'
import { docsRoute, localeFromRelativePath, SHARED_UI, type Locale } from './locales'
import { HOME_COPY, INSTALL_COMMANDS } from './locales/home'

const { page } = useData()
const locale = computed<Locale>(() => localeFromRelativePath(page.value.relativePath))
const copy = computed(() => HOME_COPY[locale.value])
const ui = computed(() => SHARED_UI[locale.value])

type InstallTabId = Exclude<keyof typeof INSTALL_COMMANDS, 'try'>
const INSTALL_TAB_IDS: InstallTabId[] = ['unix', 'windows', 'npm', 'brew', 'scoop']

const heroInstallKind = ref<InstallTabId>('unix')
const heroInstallTabs = computed(() =>
  INSTALL_TAB_IDS.map((id) => ({
    id,
    label:
      id === 'unix'
        ? copy.value.hero.osUnix
        : id === 'windows'
          ? copy.value.hero.osWindows
          : copy.value.install.rowsLabel[id],
    command: INSTALL_COMMANDS[id],
  })),
)
const heroInstall = computed(
  () => heroInstallTabs.value.find((tab) => tab.id === heroInstallKind.value) ?? heroInstallTabs.value[0],
)

const copiedId = ref('')
const copiedAnnouncement = computed(() => {
  if (!copiedId.value.startsWith('hero-')) return ''
  const id = copiedId.value.slice('hero-'.length)
  if (id === 'try') {
    return `${copy.value.install.copied} ${copy.value.install.tryLabel}`
  }
  const rowLabels = copy.value.install.rowsLabel
  if (!(id in rowLabels)) return ''
  return `${copy.value.install.copied} ${rowLabels[id as keyof typeof rowLabels]}`
})
const prefersReducedMotion = ref<boolean | null>(null)
let heroVideo: HTMLVideoElement | null = null
const heroVideoPlaying = ref(false)
let copyTimer: ReturnType<typeof setTimeout> | undefined
let motionQuery: MediaQueryList | undefined

function syncReducedMotion(): void {
  const reduced = motionQuery?.matches === true
  prefersReducedMotion.value = reduced
  if (reduced) heroVideoPlaying.value = false
}

function bindHeroVideo(el: unknown): void {
  if (el instanceof HTMLVideoElement) {
    el.setAttribute('muted', '')
    heroVideo = el
    return
  }
  heroVideo = null
}

function syncHeroVideoState(): void {
  if (heroVideo) heroVideoPlaying.value = !heroVideo.paused
}

async function toggleHeroVideo(): Promise<void> {
  const video = heroVideo
  if (!video) return
  if (video.paused) {
    try {
      await video.play()
    } catch {
      heroVideoPlaying.value = false
    }
    return
  }
  video.pause()
}

function docsHref(path: string): string {
  return withBase(docsRoute(locale.value, path))
}

async function copyCommand(id: string, command: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(command)
    copiedId.value = id
    if (copyTimer) clearTimeout(copyTimer)
    copyTimer = setTimeout(() => {
      copiedId.value = ''
    }, 2000)
  } catch {
    copiedId.value = ''
  }
}

onMounted(() => {
  motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)')
  syncReducedMotion()
  motionQuery.addEventListener('change', syncReducedMotion)
})

onBeforeUnmount(() => {
  if (copyTimer) clearTimeout(copyTimer)
  motionQuery?.removeEventListener('change', syncReducedMotion)
})
</script>

<template>
  <div class="home" :data-locale="locale">
    <a class="skip-link" href="#main-content">{{ ui.skip }}</a>
    <SiteHeader :locale="locale" />

    <main id="main-content" tabindex="-1">
      <section class="hero" aria-labelledby="hero-title">
        <div class="ft-container hero-inner">
          <div class="hero-copy">
            <h1 id="hero-title" class="hero-title">{{ copy.hero.title }}</h1>
            <p class="hero-lead">{{ copy.hero.lead }}</p>
            <div class="hero-actions">
              <a class="btn btn-primary" :href="docsHref('getting-started')">{{ copy.hero.getStarted }}</a>
              <a class="btn btn-ghost" href="https://github.com/ftooling/fcode" target="_blank" rel="noopener noreferrer">
                {{ copy.hero.viewGithub }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
              </a>
            </div>

            <div class="hero-install" data-hero-install>
              <div class="hero-install-tabs" role="tablist" :aria-label="copy.hero.installLabel">
                <button
                  v-for="tab in heroInstallTabs"
                  :key="tab.id"
                  type="button"
                  role="tab"
                  class="hero-install-tab"
                  :class="{ 'is-active': heroInstallKind === tab.id }"
                  :aria-selected="heroInstallKind === tab.id ? 'true' : 'false'"
                  :data-install-os="tab.id"
                  @click="heroInstallKind = tab.id"
                >
                  {{ tab.label }}
                </button>
              </div>
              <div class="hero-install-row">
                <code class="hero-install-cmd"><span class="term-prompt" aria-hidden="true">$</span> {{ heroInstall.command }}</code>
                <button
                  type="button"
                  class="hero-copy-btn"
                  :class="{ 'is-copied': copiedId === `hero-${heroInstall.id}` }"
                  :aria-label="`${copy.install.copyAriaPrefix} ${heroInstall.label}`"
                  data-hero-copy
                  @click="copyCommand(`hero-${heroInstall.id}`, heroInstall.command)"
                >
                  {{ copiedId === `hero-${heroInstall.id}` ? copy.install.copied : copy.install.copy }}
                </button>
              </div>
              <div class="hero-install-try" data-hero-try>
                <span class="hero-install-try-label">{{ copy.install.tryLabel }}</span>
                <code class="hero-install-try-cmd"><span class="term-prompt" aria-hidden="true">$</span> {{ INSTALL_COMMANDS.try }}</code>
                <button
                  type="button"
                  class="hero-copy-btn"
                  :class="{ 'is-copied': copiedId === 'hero-try' }"
                  :aria-label="`${copy.install.copyAriaPrefix} ${copy.install.tryLabel}`"
                  data-hero-try-copy
                  @click="copyCommand('hero-try', INSTALL_COMMANDS.try)"
                >
                  {{ copiedId === 'hero-try' ? copy.install.copied : copy.install.copy }}
                </button>
              </div>
            </div>
          </div>

          <figure class="hero-media" data-hero-media>
            <div class="home-window hero-window">
              <div class="home-window-bar" aria-hidden="true">
                <span class="home-window-dots"><span></span><span></span><span></span></span>
                <span class="home-window-title">fcode</span>
              </div>
              <video
                v-if="prefersReducedMotion === false"
                :ref="bindHeroVideo"
                class="hero-video"
                :poster="withBase('/demo/fcode-tui-welcome.webp')"
                :aria-label="copy.hero.mediaAlt"
                width="1200"
                height="720"
                autoplay
                muted
                loop
                playsinline
                preload="metadata"
                @play="syncHeroVideoState"
                @pause="syncHeroVideoState"
                @loadeddata="syncHeroVideoState"
              >
                <source :src="withBase('/demo/fcode-tui-welcome.webm')" type="video/webm" />
                <source :src="withBase('/demo/fcode-tui-welcome.mp4')" type="video/mp4" />
              </video>
              <img
                v-else
                class="hero-video-still"
                :src="withBase('/demo/fcode-tui-welcome.webp')"
                :alt="copy.hero.mediaAlt"
                width="1200"
                height="720"
                decoding="async"
              />
              <button
                v-if="prefersReducedMotion === false"
                type="button"
                class="hero-media-toggle"
                :aria-label="heroVideoPlaying ? copy.hero.pauseVideo : copy.hero.playVideo"
                :title="heroVideoPlaying ? copy.hero.pauseVideo : copy.hero.playVideo"
                data-hero-video-toggle
                @click="toggleHeroVideo"
              >
                <svg v-if="heroVideoPlaying" viewBox="0 0 16 16" width="16" height="16" fill="none" aria-hidden="true">
                  <path d="M5 3.5v9M11 3.5v9" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
                </svg>
                <svg v-else viewBox="0 0 16 16" width="16" height="16" fill="none" aria-hidden="true">
                  <path d="M5.5 3.4 12 8l-6.5 4.6V3.4Z" fill="currentColor" />
                </svg>
              </button>
            </div>
            <figcaption class="hero-media-label mono-label">{{ copy.hero.mediaLabel }}</figcaption>
          </figure>

          <div class="hero-release-row">
            <div class="hero-release-meta">
              <span class="hero-mascot">
                <img :src="withBase('/fcode-mascot.svg')" width="44" height="44" :alt="copy.hero.mascotAlt" decoding="async" />
              </span>
              <span class="status-pill is-stable">{{ copy.hero.latestRelease }}</span>
              <a class="mono-tag hero-version" href="https://github.com/ftooling/fcode/releases/tag/v1.2.0" target="_blank" rel="noopener noreferrer">
                v1.2.0<span class="sr-only"> {{ copy.hero.releaseNotes }} ({{ copy.hero.externalNewTab }})</span>
              </a>
            </div>
            <a class="hero-release-link" href="https://github.com/ftooling/fcode/releases/tag/v1.2.0" target="_blank" rel="noopener noreferrer">
              {{ copy.hero.releaseNotes }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
            </a>
            <span class="sr-only" role="status" aria-live="polite">
              {{ copiedAnnouncement }}
            </span>
          </div>
        </div>
      </section>

      <section id="highlights" class="section home-blocks-section">
        <div class="ft-container home-blocks">
          <article v-for="block in copy.blocks" :key="block.id" class="home-block" :data-home-block="block.id">
            <div class="home-block-copy">
              <h2 class="home-block-title">{{ block.title }}</h2>
              <p class="home-block-body">{{ block.body }}</p>
              <a class="text-link" :href="docsHref(block.linkPath)">{{ block.linkLabel }}</a>
            </div>

            <div class="home-block-media" :data-block-visual="block.id">
              <div v-if="block.id === 'session'" class="home-session-media">
                <figure class="shot home-session-pane">
                  <img
                    :src="withBase('/demo/fcode-tui-welcome.webp')"
                    :alt="copy.session.terminalAlt"
                    width="1200"
                    height="720"
                    loading="lazy"
                    decoding="async"
                  />
                </figure>
                <figure class="shot home-session-pane">
                  <img
                    class="dark-only"
                    :src="withBase('/demo/fcode-desktop-session-dark.webp')"
                    :alt="copy.session.desktopDarkAlt"
                    width="1680"
                    height="1050"
                    loading="lazy"
                    decoding="async"
                  />
                  <img
                    class="light-only"
                    :src="withBase('/demo/fcode-desktop-session-light.webp')"
                    :alt="copy.session.desktopLightAlt"
                    width="1680"
                    height="1050"
                    loading="lazy"
                    decoding="async"
                  />
                </figure>
              </div>

              <div v-else-if="block.id === 'edits'" class="home-window home-edit" role="group" :aria-label="copy.edit.ariaLabel">
                <div class="home-window-bar" aria-hidden="true">
                  <span class="home-window-dots"><span></span><span></span><span></span></span>
                  <span class="home-window-title">{{ copy.edit.windowTitle }}</span>
                </div>
                <div class="home-edit-body">
                  <p class="home-edit-row">
                    <span class="home-edit-label">{{ copy.edit.sawLabel }}</span>
                    <code>{{ copy.edit.sawLine }}</code>
                  </p>
                  <p class="home-edit-row">
                    <span class="home-edit-label">{{ copy.edit.fileLabel }}</span>
                    <code>{{ copy.edit.fileLine }}</code>
                  </p>
                  <p class="home-edit-row is-result">
                    <span class="home-edit-label">{{ copy.edit.resultLabel }}</span>
                    <code>{{ copy.edit.result }}</code>
                  </p>
                  <p class="home-edit-row is-undo">
                    <span class="home-edit-label">{{ copy.edit.undoLabel }}</span>
                    <code><span class="term-prompt" aria-hidden="true">$</span> {{ copy.edit.undoLine }}</code>
                  </p>
                </div>
              </div>

              <div v-else-if="block.id === 'sandbox'" class="home-window home-sandbox" role="group" :aria-label="copy.sandbox.ariaLabel">
                <div class="home-window-bar" aria-hidden="true">
                  <span class="home-window-dots"><span></span><span></span><span></span></span>
                  <span class="home-window-title">{{ copy.sandbox.windowTitle }}</span>
                </div>
                <ul class="home-sandbox-rows">
                  <li
                    v-for="row in copy.sandbox.rows"
                    :key="row.id"
                    class="home-sandbox-row"
                    :class="`is-${row.tone}`"
                    :data-sandbox-row="row.id"
                  >
                    <span class="home-sandbox-icon" aria-hidden="true">
                      <svg v-if="row.tone === 'allow'" viewBox="0 0 16 16" width="16" height="16" fill="none">
                        <path d="M3.2 8.4 6.4 11.6 12.8 4.8" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
                      </svg>
                      <svg v-else viewBox="0 0 16 16" width="16" height="16" fill="none">
                        <path d="M4.2 4.2 11.8 11.8M11.8 4.2 4.2 11.8" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
                      </svg>
                    </span>
                    <span class="home-sandbox-label">{{ row.label }}</span>
                    <span class="home-sandbox-state">{{ row.state }}</span>
                  </li>
                </ul>
              </div>

              <div v-else-if="block.id === 'models'" class="home-window home-models" role="group" :aria-label="copy.models.ariaLabel">
                <div class="home-window-bar" aria-hidden="true">
                  <span class="home-window-dots"><span></span><span></span><span></span></span>
                  <span class="home-window-title">{{ copy.models.windowTitle }}</span>
                </div>
                <ul class="home-model-names">
                  <li v-for="name in copy.models.names" :key="name" class="home-model-name">{{ name }}</li>
                </ul>
              </div>
            </div>
          </article>
        </div>
      </section>

      <section id="speed" class="section home-brief-section">
        <div class="ft-container">
          <div class="home-speed">
            <h2 class="home-brief-title">{{ copy.speed.title }}</h2>
            <div class="home-speed-metrics">
              <div v-for="metric in copy.speed.metrics" :key="metric.value" class="home-speed-metric">
                <span class="home-speed-value">{{ metric.value }}</span>
                <span class="home-speed-caption">{{ metric.caption }}</span>
              </div>
            </div>
            <div class="home-brief-links">
              <a class="text-link" :href="docsHref('benchmarks')">{{ copy.speed.benchmarks }}</a>
              <a class="text-link" href="https://github.com/ftooling/fcode/blob/main/benchmarks/results.json" target="_blank" rel="noopener noreferrer">
                {{ copy.speed.source }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
              </a>
            </div>
          </div>

          <div class="home-addons">
            <p class="mono-label">{{ copy.addons.label }}</p>
            <div class="home-addon-grid">
              <article v-for="item in copy.addons.items" :key="item.href" class="home-addon-card">
                <h3>
                  <a :href="item.href" target="_blank" rel="noopener noreferrer">
                    {{ item.name }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
                  </a>
                </h3>
                <p>{{ item.description }}</p>
              </article>
            </div>
          </div>

          <nav class="home-next" :aria-label="copy.next.ariaLabel">
            <span class="mono-label">{{ copy.next.label }}</span>
            <a class="text-link" :href="docsHref('getting-started')">{{ copy.next.gettingStarted }}</a>
            <a class="text-link" href="https://github.com/ftooling/fcode" target="_blank" rel="noopener noreferrer">
              {{ copy.next.github }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
            </a>
            <a class="text-link" href="https://github.com/ftooling/fcode/releases" target="_blank" rel="noopener noreferrer">
              {{ copy.next.releases }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
            </a>
          </nav>
        </div>
      </section>
    </main>

    <SiteFooter :locale="locale" />
  </div>
</template>
