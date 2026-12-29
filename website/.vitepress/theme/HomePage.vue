<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue'
import { useData, withBase } from 'vitepress'
import ProductShowcase from './ProductShowcase.vue'
import SiteFooter from './SiteFooter.vue'
import SiteHeader from './SiteHeader.vue'
import { docsRoute, localeFromRelativePath, SHARED_UI, type Locale } from './locales'
import { HOME_COPY, INSTALL_COMMANDS } from './locales/home'

const { page } = useData()
const locale = computed<Locale>(() => localeFromRelativePath(page.value.relativePath))
const copy = computed(() => HOME_COPY[locale.value])
const ui = computed(() => SHARED_UI[locale.value])

const heroInstallKind = ref<'unix' | 'windows'>('unix')
const heroInstall = computed(() => ({
  id: heroInstallKind.value,
  label: heroInstallKind.value === 'unix' ? copy.value.install.rowsLabel.unix : copy.value.install.rowsLabel.windows,
  command: heroInstallKind.value === 'unix' ? INSTALL_COMMANDS.unix : INSTALL_COMMANDS.windows,
}))

const copiedId = ref('')
let copyTimer: ReturnType<typeof setTimeout> | undefined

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

onBeforeUnmount(() => {
  if (copyTimer) clearTimeout(copyTimer)
})
</script>

<template>
  <div class="home" :data-locale="locale">
    <a class="skip-link" href="#main-content">{{ ui.skip }}</a>
    <SiteHeader :locale="locale" />

    <main id="main-content" tabindex="-1">
      <section class="hero" aria-labelledby="hero-title">
        <div class="ft-container hero-inner">
          <p class="kicker">{{ copy.hero.kicker }}</p>
          <h1 id="hero-title" class="hero-title">
            {{ copy.hero.titleLead }}
            <span class="hero-title-accent">{{ copy.hero.titleAccent }}</span>
          </h1>
          <p class="hero-lead">{{ copy.hero.lead }}</p>
          <div class="hero-actions">
            <a class="btn btn-primary" :href="docsHref('getting-started')">{{ copy.hero.getStarted }}</a>
            <a class="btn btn-ghost" :href="docsHref('cli-tui')">{{ copy.hero.cliTui }}</a>
            <a class="btn btn-ghost" href="https://github.com/ftooling/fcode" target="_blank" rel="noopener noreferrer">
              {{ copy.hero.viewGithub }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
            </a>
          </div>

          <div class="hero-install" data-hero-install>
            <div class="hero-install-tabs" role="tablist" :aria-label="copy.hero.installLabel">
              <button
                type="button"
                role="tab"
                class="hero-install-tab"
                :class="{ 'is-active': heroInstallKind === 'unix' }"
                :aria-selected="heroInstallKind === 'unix' ? 'true' : 'false'"
                data-install-os="unix"
                @click="heroInstallKind = 'unix'"
              >
                {{ copy.hero.osUnix }}
              </button>
              <button
                type="button"
                role="tab"
                class="hero-install-tab"
                :class="{ 'is-active': heroInstallKind === 'windows' }"
                :aria-selected="heroInstallKind === 'windows' ? 'true' : 'false'"
                data-install-os="windows"
                @click="heroInstallKind = 'windows'"
              >
                {{ copy.hero.osWindows }}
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
          </div>

          <div class="hero-release-row">
            <div class="hero-release-meta">
              <span class="hero-mascot">
                <img :src="withBase('/fcode-mascot.svg')" width="44" height="44" :alt="copy.hero.mascotAlt" decoding="async" />
              </span>
              <span class="status-pill is-stable">{{ copy.hero.latestRelease }}</span>
              <a class="mono-tag hero-version" href="https://github.com/ftooling/fcode/releases/tag/v1.0.10" target="_blank" rel="noopener noreferrer">
                v1.0.10<span class="sr-only"> {{ copy.hero.releaseNotes }} ({{ copy.hero.externalNewTab }})</span>
              </a>
            </div>
            <a class="hero-release-link" href="https://github.com/ftooling/fcode/releases/tag/v1.0.10" target="_blank" rel="noopener noreferrer">
              {{ copy.hero.releaseNotes }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
            </a>
            <span class="sr-only" role="status" aria-live="polite">
              {{ copiedId ? `${copy.install.copied} ${heroInstall.label}` : '' }}
            </span>
          </div>
        </div>
      </section>

      <section id="explorer" class="section explorer-section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">{{ copy.explorer.kicker }}</p>
            <h2 class="section-title">{{ copy.explorer.title }}</h2>
            <p class="section-lead">{{ copy.explorer.lead }}</p>
          </div>
          <ProductShowcase :locale="locale" />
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
            <figure class="shot home-block-shot">
              <template v-if="block.darkImage && block.lightImage">
                <img class="dark-only" :src="withBase(block.darkImage)" :alt="block.alt" :width="block.width" :height="block.height" loading="lazy" decoding="async" />
                <img class="light-only" :src="withBase(block.lightImage)" :alt="block.alt" :width="block.width" :height="block.height" loading="lazy" decoding="async" />
              </template>
              <img v-else-if="block.image" :src="withBase(block.image)" :alt="block.alt" :width="block.width" :height="block.height" loading="lazy" decoding="async" />
            </figure>
          </article>
        </div>
      </section>

      <section id="speed" class="section home-brief-section">
        <div class="ft-container">
          <div class="home-speed">
            <h2 class="home-brief-title">{{ copy.speed.title }}</h2>
            <p class="home-brief-body">{{ copy.speed.body }}</p>
            <div class="home-brief-links">
              <a class="text-link" :href="docsHref('benchmarks')">{{ copy.speed.benchmarks }}</a>
              <a class="text-link" href="https://github.com/ftooling/fcode/blob/main/benchmarks/results.json" target="_blank" rel="noopener noreferrer">
                {{ copy.speed.source }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
              </a>
            </div>
          </div>
          <p class="home-addons">
            <span class="mono-label">{{ copy.addons.label }}</span>
            <template v-for="(item, index) in copy.addons.items" :key="item.href">
              <a class="text-link" :href="item.href" target="_blank" rel="noopener noreferrer">
                {{ item.label }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
              </a>
              <span v-if="index < copy.addons.items.length - 1" class="note-sep" aria-hidden="true">·</span>
            </template>
          </p>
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
