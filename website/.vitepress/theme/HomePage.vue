<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue'
import { useData, withBase } from 'vitepress'
import EcosystemStrip from './EcosystemStrip.vue'
import ProductShowcase from './ProductShowcase.vue'
import SiteFooter from './SiteFooter.vue'
import SiteHeader from './SiteHeader.vue'
import SurfaceCards from './SurfaceCards.vue'
import { docsRoute, localeFromRelativePath, SHARED_UI, type Locale } from './locales'
import { BENCHMARK_ROWS, HOME_COPY, INSTALL_COMMANDS } from './locales/home'
import { SURFACES } from './locales/site'

const { page } = useData()
const locale = computed<Locale>(() => localeFromRelativePath(page.value.relativePath))
const copy = computed(() => HOME_COPY[locale.value])
const surfaces = computed(() => SURFACES[locale.value])
const ui = computed(() => SHARED_UI[locale.value])

const installRows = computed(() => [
  { id: 'unix', label: copy.value.install.rowsLabel.unix, command: INSTALL_COMMANDS.unix },
  { id: 'windows', label: copy.value.install.rowsLabel.windows, command: INSTALL_COMMANDS.windows },
  { id: 'brew', label: copy.value.install.rowsLabel.brew, command: INSTALL_COMMANDS.brew },
])

const heroInstallKind = ref<'unix' | 'windows'>('unix')
const heroInstall = computed(() => ({
  id: heroInstallKind.value,
  label: heroInstallKind.value === 'unix' ? copy.value.install.rowsLabel.unix : copy.value.install.rowsLabel.windows,
  command: heroInstallKind.value === 'unix' ? INSTALL_COMMANDS.unix : INSTALL_COMMANDS.windows,
}))

const copiedId = ref('')
const copiedLabel = computed(
  () => installRows.value.find((row) => row.id === copiedId.value)?.label ?? '',
)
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
              <span class="hero-release-date">2026-12-28</span>
            </div>
            <a class="hero-release-meta hero-release-pre" :href="copy.hero.prereleaseHref" target="_blank" rel="noopener noreferrer">
              <span class="status-pill">{{ copy.hero.prereleaseLabel }}</span>
              <span class="mono-tag">{{ copy.hero.prereleaseTag }}</span>
              <span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
            </a>
            <a class="hero-release-link" href="https://github.com/ftooling/fcode/releases/tag/v1.0.10" target="_blank" rel="noopener noreferrer">
              {{ copy.hero.releaseNotes }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
            </a>
          </div>
        </div>
      </section>

      <section id="surfaces" class="section surfaces-section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">{{ surfaces.kicker }}</p>
            <h2 class="section-title">{{ surfaces.title }}</h2>
            <p class="section-lead">{{ surfaces.lead }}</p>
          </div>
          <SurfaceCards :locale="locale" />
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

      <section id="ecosystem-section" class="section ecosystem-section">
        <div class="ft-container">
          <EcosystemStrip :locale="locale" />
        </div>
      </section>

      <section id="engine" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">{{ copy.engine.kicker }}</p>
            <h2 class="section-title">{{ copy.engine.title }}</h2>
            <p class="section-lead">{{ copy.engine.lead }}</p>
          </div>
          <div class="feature-grid">
            <article v-for="(feature, index) in copy.features" :key="feature.title" class="feature-card">
              <span class="feature-num mono-label">{{ String(index + 1).padStart(2, '0') }}</span>
              <h3>{{ feature.title }}</h3>
              <p>{{ feature.body }}</p>
            </article>
          </div>
        </div>
      </section>

      <section id="release" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">{{ copy.release.kicker }}</p>
            <h2 class="section-title">{{ copy.release.title }}</h2>
            <p class="section-lead">{{ copy.release.lead }}</p>
          </div>
          <div class="ledger release-ledger">
            <article v-for="(item, index) in copy.releaseItems" :key="item.title" class="ledger-row">
              <span class="ledger-num mono-tag">{{ String(index + 1).padStart(2, '0') }}</span>
              <h3 class="ledger-title">{{ item.title }}</h3>
              <p class="ledger-body">{{ item.body }}</p>
            </article>
          </div>
        </div>
      </section>

      <section id="install" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">{{ copy.install.kicker }}</p>
            <h2 class="section-title">{{ copy.install.title }}</h2>
            <p class="section-lead">
              {{ copy.install.lead }}
              <a class="text-link" href="https://github.com/ftooling/fcode/releases/tag/v1.0.10" target="_blank" rel="noopener noreferrer">
                {{ copy.install.openRelease }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
              </a>
            </p>
          </div>
          <div class="install-list">
            <div v-for="row in installRows" :key="row.id" class="install-row">
              <span class="mono-label">{{ row.label }}</span>
              <code class="install-command">{{ row.command }}</code>
              <button type="button" class="copy-control" :class="{ 'is-copied': copiedId === row.id }" :aria-label="`${copiedId === row.id ? copy.install.copied : copy.install.copy} ${row.label}`" @click="copyCommand(row.id, row.command)">
                {{ copiedId === row.id ? copy.install.copied : copy.install.copy }}
              </button>
            </div>
          </div>
          <p class="section-note">
            <span>{{ copy.install.binariesLabel }}</span> {{ copy.install.binaries }}
            <span class="note-sep">·</span>
            <a class="text-link" :href="docsHref('getting-started')">{{ copy.install.buildFromSource }}</a>
          </p>
          <span class="sr-only" role="status" aria-live="polite">{{ copiedId ? `${copy.install.copied} ${copiedLabel}` : '' }}</span>
        </div>
      </section>

      <section id="benchmarks" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">{{ copy.benchmarks.kicker }}</p>
            <h2 class="section-title">{{ copy.benchmarks.title }}</h2>
            <p class="section-lead">{{ copy.benchmarks.lead }}</p>
          </div>
          <div class="table-wrap">
            <table class="bench-table">
              <caption class="sr-only">{{ copy.benchmarks.title }}</caption>
              <thead>
                <tr>
                  <th v-for="column in copy.benchmarks.columns" :key="column" scope="col">{{ column }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="row in BENCHMARK_ROWS" :key="row.tool" :class="{ 'is-fcode': row.tool === 'fcode' }">
                  <td><code>{{ row.tool }}</code></td>
                  <td>{{ row.ubuntu }}</td>
                  <td>{{ row.windows }}</td>
                  <td>{{ row.rss }}</td>
                  <td>{{ row.cold }}</td>
                  <td>{{ row.size }}</td>
                </tr>
              </tbody>
            </table>
          </div>
          <p class="table-note">{{ copy.benchmarks.note }}</p>
          <div class="section-links">
            <a class="text-link" :href="docsHref('benchmarks')">{{ copy.benchmarks.fullMethodology }}</a>
            <a class="text-link" href="https://github.com/ftooling/fcode/actions/runs/51396888809" target="_blank" rel="noopener noreferrer">
              {{ copy.benchmarks.ciRun }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
            </a>
          </div>
        </div>
      </section>

      <section id="verticals" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">{{ copy.verticals.kicker }}</p>
            <h2 class="section-title">{{ copy.verticals.title }}</h2>
            <p class="section-lead">{{ copy.verticals.lead }}</p>
          </div>
          <div class="vertical-grid">
            <article v-for="pack in copy.verticals.items" :key="pack.product" class="vertical-card" :data-product="pack.product">
              <div class="vertical-head">
                <div>
                  <h3 class="vertical-name">{{ pack.name }}</h3>
                  <p class="vertical-role">{{ pack.role }}</p>
                </div>
                <span class="status-stamp">{{ pack.status }}</span>
              </div>
              <p class="vertical-body">{{ pack.body }}</p>
              <div class="vertical-links">
                <a class="text-link" :href="`https://github.com/ftooling/${pack.product}`" target="_blank" rel="noopener noreferrer">
                  {{ copy.verticals.github }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
                </a>
                <a class="text-link" :href="`https://github.com/ftooling/${pack.product}/releases/tag/v0.1.0`" target="_blank" rel="noopener noreferrer">
                  {{ copy.verticals.releaseLabel }}<span class="sr-only"> ({{ copy.hero.externalNewTab }})</span>
                </a>
              </div>
            </article>
          </div>
        </div>
      </section>

      <section id="standards" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">{{ copy.standards.kicker }}</p>
            <h2 class="section-title">{{ copy.standards.title }}</h2>
            <p class="section-lead">{{ copy.standards.lead }}</p>
          </div>
          <div class="ledger standard-ledger">
            <article v-for="standard in copy.standards.items" :key="standard.name" class="ledger-row">
              <span class="ledger-num mono-label">{{ copy.standards.stdLabel }}</span>
              <h3 class="ledger-title">{{ standard.name }}</h3>
              <p class="ledger-body">{{ standard.detail }}</p>
            </article>
          </div>
          <div class="section-links">
            <a class="text-link" :href="docsHref('standards')">{{ copy.standards.reference }}</a>
            <a class="text-link" :href="docsHref('security')">{{ copy.standards.security }}</a>
          </div>
        </div>
      </section>

      <section id="name" class="section">
        <div class="ft-container name-grid">
          <div>
            <p class="kicker">{{ copy.name.kicker }}</p>
            <h2 class="section-title">{{ copy.name.title }}</h2>
            <p class="section-lead">{{ copy.name.lead }}</p>
          </div>
          <div class="name-badge">
            <img :src="withBase('/fcode-mascot.svg')" width="72" height="72" :alt="copy.name.mascotAlt" decoding="async" />
            <div>
              <p class="mono-label">{{ copy.name.badgeKicker }}</p>
              <p class="name-facts">{{ copy.name.badgeFacts }}</p>
            </div>
          </div>
        </div>
      </section>
    </main>

    <SiteFooter :locale="locale" />
  </div>
</template>
