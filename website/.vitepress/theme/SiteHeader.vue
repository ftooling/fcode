<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { withBase } from 'vitepress'
import BrandWordmark from './BrandWordmark.vue'

const menuOpen = ref(false)
const theme = ref<'dark' | 'light'>('dark')
const menuButton = ref<HTMLButtonElement | null>(null)

const navLinks = [
  { label: 'Guide', href: withBase('/getting-started') },
  { label: 'CLI & TUI', href: withBase('/cli-tui') },
  { label: 'Desktop', href: withBase('/desktop') },
  { label: 'Swarm', href: withBase('/swarm') },
  { label: 'Benchmarks', href: withBase('/benchmarks') },
]

function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape' && menuOpen.value) {
    closeMenu()
    menuButton.value?.focus()
  }
}

function closeMenu(): void {
  menuOpen.value = false
}

function toggleTheme(): void {
  const next = theme.value === 'dark' ? 'light' : 'dark'
  theme.value = next
  if (typeof document === 'undefined') return
  const root = document.documentElement
  root.classList.toggle('dark', next === 'dark')
  root.style.colorScheme = next
  const meta = document.querySelector('meta[name="theme-color"]')
  if (meta) meta.setAttribute('content', next === 'dark' ? '#090d12' : '#f4f5f7')
  try {
    localStorage.setItem('vitepress-theme-appearance', next)
  } catch {
    // Storage can be unavailable; the toggle still works for this page.
  }
}

watch(menuOpen, (open) => {
  if (typeof document !== 'undefined') document.body.classList.toggle('menu-open', open)
})

onMounted(() => {
  theme.value = document.documentElement.classList.contains('dark') ? 'dark' : 'light'
  window.addEventListener('keydown', onKeydown)
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeydown)
  if (typeof document !== 'undefined') document.body.classList.remove('menu-open')
})
</script>

<template>
  <header class="site-header">
    <div class="ft-container header-inner">
      <div class="brand-lockup">
        <a class="brand-mark-link" :href="withBase('/')" aria-label="fcode home">
          <img class="brand-mark mark-on-dark" :src="withBase('/fcode-mark-on-dark.svg')" width="30" height="30" alt="" decoding="async" />
          <img class="brand-mark mark-on-light" :src="withBase('/fcode-mark-light.svg')" width="30" height="30" alt="" decoding="async" />
        </a>
        <a class="brand-home" :href="withBase('/')" aria-label="fcode home">
          <BrandWordmark formal="fcode" playful="f*ckcode" />
        </a>
      </div>

      <nav class="site-nav" aria-label="Primary navigation">
        <a v-for="link in navLinks" :key="link.href" :href="link.href">{{ link.label }}</a>
        <a href="https://ftooling.dev/" target="_blank" rel="noopener noreferrer">
          ftooling.dev<span class="sr-only"> (opens in new tab)</span>
        </a>
        <a href="https://ftooling.dev/blog/" target="_blank" rel="noopener noreferrer">
          Blog<span class="sr-only"> (opens in new tab)</span>
        </a>
      </nav>

      <div class="header-controls">
        <a class="release-chip" href="https://github.com/ftooling/fcode/releases/tag/v1.0.6" target="_blank" rel="noopener noreferrer">
          v1.0.6<span class="sr-only"> release (opens in new tab)</span>
        </a>
        <button
          ref="menuButton"
          type="button"
          class="icon-btn menu-toggle"
          :aria-expanded="menuOpen ? 'true' : 'false'"
          aria-controls="mobile-nav-panel"
          aria-label="Toggle navigation menu"
          @click="menuOpen = !menuOpen"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 4h12M2 8h12M2 12h12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" /></svg>
        </button>
        <button
          type="button"
          class="icon-btn theme-toggle"
          :aria-label="theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'"
          @click="toggleTheme"
        >
          <svg v-if="theme === 'dark'" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="3" fill="none" stroke="currentColor" stroke-width="1.4" /><path d="M8 1.2v1.6M8 13.2v1.6M1.2 8h1.6M13.2 8h1.6M3.2 3.2l1.1 1.1M11.7 11.7l1.1 1.1M12.8 3.2l-1.1 1.1M4.3 11.7l-1.1 1.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" /></svg>
          <svg v-else viewBox="0 0 16 16" aria-hidden="true"><path d="M12.8 9.8A5.2 5.2 0 0 1 6.2 3.2a5.6 5.6 0 1 0 6.6 6.6Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" /></svg>
        </button>
        <a class="icon-btn github-link" href="https://github.com/ftooling/fcode" target="_blank" rel="noopener noreferrer" aria-label="fcode GitHub repository (opens in new tab)">
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.3a6.7 6.7 0 0 0-2.1 13c.3.1.5-.1.5-.4v-1.2c-1.9.4-2.3-.8-2.3-.8-.3-.8-.8-1-1-1-.8-.5 0-.5.1-.5.9.1 1.4 1 1.4 1 .8 1.3 2 .9 2.5.7.1-.6.3-1 .6-1.2-1.5-.2-3.1-.8-3.1-3.4 0-.7.3-1.3.7-1.8-.1-.2-.3-.9.1-1.8 0 0 .6-.2 1.8.7a6.3 6.3 0 0 1 3.4 0c1.2-.9 1.8-.7 1.8-.7.4.9.2 1.6.1 1.8.5.5.7 1.1.7 1.8 0 2.6-1.6 3.2-3.1 3.4.3.2.5.6.5 1.3v1.9c0 .3.2.5.5.4A6.7 6.7 0 0 0 8 1.3Z" fill="currentColor" /></svg>
        </a>
      </div>
    </div>

    <div v-if="menuOpen" id="mobile-nav-panel" class="mobile-panel">
      <nav class="ft-container mobile-nav" aria-label="Mobile navigation">
        <a v-for="link in navLinks" :key="`m-${link.href}`" :href="link.href" @click="closeMenu">{{ link.label }}</a>
        <a href="https://ftooling.dev/" target="_blank" rel="noopener noreferrer" @click="closeMenu">ftooling.dev<span class="sr-only"> (opens in new tab)</span></a>
        <a href="https://ftooling.dev/blog/" target="_blank" rel="noopener noreferrer" @click="closeMenu">Blog<span class="sr-only"> (opens in new tab)</span></a>
        <a href="https://github.com/ftooling/fcode" target="_blank" rel="noopener noreferrer" @click="closeMenu">GitHub<span class="sr-only"> (opens in new tab)</span></a>
      </nav>
    </div>
  </header>
</template>
