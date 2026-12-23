<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { withBase } from 'vitepress'
import BrandWordmark from './BrandWordmark.vue'

const docsLinks = [
  { label: 'Getting Started', href: withBase('/getting-started') },
  { label: 'CLI & TUI', href: withBase('/cli-tui') },
  { label: 'Desktop App', href: withBase('/desktop') },
  { label: 'Swarm', href: withBase('/swarm') },
  { label: 'Extensions', href: withBase('/extensions') },
  { label: 'Benchmarks', href: withBase('/benchmarks') },
  { label: 'Open Standards', href: withBase('/standards') },
]

const productLinks = [
  { label: 'ftooling.dev', href: 'https://ftooling.dev/' },
  { label: 'Blog', href: 'https://ftooling.dev/blog/' },
  { label: 'fsecurity', href: 'https://github.com/ftooling/fsecurity' },
  { label: 'fmath', href: 'https://github.com/ftooling/fmath' },
  { label: 'freverse', href: 'https://github.com/ftooling/freverse' },
  { label: 'vertical-template', href: 'https://github.com/ftooling/vertical-template' },
]

const projectLinks = [
  { label: 'GitHub', href: 'https://github.com/ftooling/fcode' },
  { label: 'Releases', href: 'https://github.com/ftooling/fcode/releases' },
  { label: 'Security', href: withBase('/security'), internal: true },
  { label: 'Privacy', href: withBase('/privacy'), internal: true },
  { label: 'Contributing', href: withBase('/contributing'), internal: true },
]
</script>

<template>
  <footer class="site-footer">
    <div class="ft-container">
      <div class="footer-top">
        <div class="footer-lockup">
          <div class="brand-lockup">
            <span class="brand-mark-link" aria-hidden="true">
              <img class="brand-mark mark-on-dark" :src="withBase('/fcode-mark-on-dark.svg')" width="30" height="30" alt="" decoding="async" />
              <img class="brand-mark mark-on-light" :src="withBase('/fcode-mark-light.svg')" width="30" height="30" alt="" decoding="async" />
            </span>
            <BrandWordmark formal="fcode" playful="f*ckcode" />
          </div>
          <p class="footer-tagline">Native coding-agent harness. One event-sourced Rust daemon behind a Ratatui terminal, a Tauri v2 desktop app, a CLI, MCP, ACP, and built-in /swarm.</p>
        </div>
        <div class="footer-cols">
          <div class="footer-col">
            <p class="footer-col-title mono-label">Docs</p>
            <a v-for="link in docsLinks" :key="link.href" :href="link.href">{{ link.label }}</a>
          </div>
          <div class="footer-col">
            <p class="footer-col-title mono-label">Ecosystem</p>
            <a v-for="link in productLinks" :key="link.href" :href="link.href" target="_blank" rel="noopener noreferrer">
              {{ link.label }}<span class="sr-only"> (opens in new tab)</span>
            </a>
          </div>
          <div class="footer-col">
            <p class="footer-col-title mono-label">Project</p>
            <template v-for="link in projectLinks" :key="link.href">
              <a v-if="link.internal" :href="link.href">{{ link.label }}</a>
              <a v-else :href="link.href" target="_blank" rel="noopener noreferrer">
                {{ link.label }}<span class="sr-only"> (opens in new tab)</span>
              </a>
            </template>
          </div>
        </div>
      </div>
      <div class="footer-bottom">
        <span>Native coding-agent harness · AGPL-3.0-or-later</span>
        <span>Copyright (C) 2026 Furkan Köykıran</span>
      </div>
    </div>
  </footer>
</template>
