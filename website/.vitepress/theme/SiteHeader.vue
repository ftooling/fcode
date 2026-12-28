<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useData, withBase } from 'vitepress'
import BrandWordmark from './BrandWordmark.vue'
import LocaleSwitcher from './LocaleSwitcher.vue'
import {
  docsRoute,
  localeFromRelativePath,
  portalUrl,
  SHARED_UI,
  type Locale,
} from './locales'
import { siteChrome } from './locales/site'

const props = defineProps<{ locale?: Locale }>()
const { page } = useData()
const resolvedLocale = computed<Locale>(
  () => props.locale ?? localeFromRelativePath(page.value.relativePath),
)
const copy = computed(() => siteChrome(resolvedLocale.value))
const ui = computed(() => SHARED_UI[resolvedLocale.value])

const menuOpen = ref(false)
const theme = ref<'dark' | 'light'>('dark')
const menuButton = ref<HTMLButtonElement | null>(null)
const mobilePanel = ref<HTMLElement | null>(null)

const homeHref = computed(() => withBase(docsRoute(resolvedLocale.value)))
const portalHref = computed(() => portalUrl(resolvedLocale.value))
const blogHref = computed(() => portalUrl(resolvedLocale.value, 'blog/'))

function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape' && menuOpen.value) {
    closeMenu()
    menuButton.value?.focus()
    return
  }
  if (event.key !== 'Tab' || !menuOpen.value) return
  const links = mobilePanel.value
    ? [...mobilePanel.value.querySelectorAll<HTMLAnchorElement>('a[href]')]
    : []
  if (links.length === 0) return
  const first = links[0]
  const last = links[links.length - 1]
  const active = document.activeElement
  if (event.shiftKey) {
    if (active === first || active === menuButton.value) {
      event.preventDefault()
      ;(active === menuButton.value ? last : menuButton.value)?.focus()
    }
  } else if (active === last || active === menuButton.value) {
    event.preventDefault()
    ;(active === last ? menuButton.value : first)?.focus()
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

watch(menuOpen, async (open) => {
  if (typeof document !== 'undefined') document.body.classList.toggle('menu-open', open)
  if (open) {
    await nextTick()
    mobilePanel.value?.querySelector<HTMLElement>('a[href],button')?.focus()
  }
})

watch(resolvedLocale, () => {
  closeMenu()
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
  <header class="site-header" :data-locale="resolvedLocale">
    <div class="ft-container header-inner">
      <div class="brand-lockup">
        <a class="brand-home" :href="homeHref" :aria-label="ui.homeLabel">
          <span class="brand-mark-link" aria-hidden="true">
            <img class="brand-mark mark-on-dark" :src="withBase('/fcode-mark-on-dark.svg')" width="30" height="30" alt="" decoding="async" />
            <img class="brand-mark mark-on-light" :src="withBase('/fcode-mark-light.svg')" width="30" height="30" alt="" decoding="async" />
          </span>
          <BrandWordmark formal="fcode" playful="f*ckcode" />
        </a>
      </div>

      <nav class="site-nav" :aria-label="ui.primaryNavLabel">
        <a
          v-for="link in copy.navLinks"
          :key="link.path"
          :href="withBase(docsRoute(resolvedLocale, link.path))"
        >
          {{ link.label }}
        </a>
        <a :href="portalHref" target="_self">{{ copy.portalLabel }}</a>
        <a :href="blogHref" target="_self">{{ copy.blogLabel }}</a>
      </nav>

      <div class="header-controls">
        <LocaleSwitcher :locale="resolvedLocale" />
        <a class="release-chip" href="https://github.com/ftooling/fcode/releases/tag/v1.0.10" target="_blank" rel="noopener noreferrer">
          v1.0.10<span class="sr-only"> {{ copy.releaseNote }} ({{ copy.externalLabel }})</span>
        </a>
        <button
          ref="menuButton"
          type="button"
          class="icon-btn menu-toggle"
          :aria-expanded="menuOpen ? 'true' : 'false'"
          aria-controls="mobile-nav-panel"
          :aria-label="ui.menuToggle"
          @click="menuOpen = !menuOpen"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 4h12M2 8h12M2 12h12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" /></svg>
        </button>
        <button
          type="button"
          class="icon-btn theme-toggle"
          :aria-label="theme === 'dark' ? ui.themeToLight : ui.themeToDark"
          @click="toggleTheme"
        >
          <svg v-if="theme === 'dark'" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="3" fill="none" stroke="currentColor" stroke-width="1.4" /><path d="M8 1.2v1.6M8 13.2v1.6M1.2 8h1.6M13.2 8h1.6M3.2 3.2l1.1 1.1M11.7 11.7l1.1 1.1M12.8 3.2l-1.1 1.1M4.3 11.7l-1.1 1.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" /></svg>
          <svg v-else viewBox="0 0 16 16" aria-hidden="true"><path d="M12.8 9.8A5.2 5.2 0 0 1 6.2 3.2a5.6 5.6 0 1 0 6.6 6.6Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" /></svg>
        </button>
        <a class="icon-btn github-link" href="https://github.com/ftooling/fcode" target="_blank" rel="noopener noreferrer" :aria-label="`${copy.githubLabel} (${copy.externalLabel})`">
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.3a6.7 6.7 0 0 0-2.1 13c.3.1.5-.1.5-.4v-1.2c-1.9.4-2.3-.8-2.3-.8-.3-.8-.8-1-1-1-.8-.5 0-.5.1-.5.9.1 1.4 1 1.4 1 .8 1.3 2 .9 2.5.7.1-.6.3-1 .6-1.2-1.5-.2-3.1-.8-3.1-3.4 0-.7.3-1.3.7-1.8-.1-.2-.3-.9.1-1.8 0 0 .6-.2 1.8.7a6.3 6.3 0 0 1 3.4 0c1.2-.9 1.8-.7 1.8-.7.4.9.2 1.6.1 1.8.5.5.7 1.1.7 1.8 0 2.6-1.6 3.2-3.1 3.4.3.2.5.6.5 1.3v1.9c0 .3.2.5.5.4A6.7 6.7 0 0 0 8 1.3Z" fill="currentColor" /></svg>
        </a>
      </div>
    </div>

    <div v-show="menuOpen" id="mobile-nav-panel" ref="mobilePanel" class="mobile-panel">
      <nav class="ft-container mobile-nav" :aria-label="ui.mobileNavLabel">
        <a
          v-for="link in copy.navLinks"
          :key="`m-${link.path}`"
          :href="withBase(docsRoute(resolvedLocale, link.path))"
          @click="closeMenu"
        >
          {{ link.label }}
        </a>
        <a :href="portalHref" target="_self" @click="closeMenu">{{ copy.portalLabel }}</a>
        <a :href="blogHref" target="_self" @click="closeMenu">{{ copy.blogLabel }}</a>
        <a href="https://github.com/ftooling/fcode" target="_blank" rel="noopener noreferrer" @click="closeMenu">
          GitHub<span class="sr-only"> ({{ copy.externalLabel }})</span>
        </a>
        <div class="mobile-lang">
          <LocaleSwitcher :locale="resolvedLocale" />
        </div>
      </nav>
    </div>
  </header>
</template>
