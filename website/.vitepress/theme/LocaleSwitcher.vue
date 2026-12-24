<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, onMounted, watch } from 'vue'
import { useData, withBase } from 'vitepress'
import { rememberLocale, SHARED_UI, type Locale } from './locales'

const props = defineProps<{ locale?: Locale }>()
const { page } = useData()

const relativePath = computed(() => page.value.relativePath || 'index.md')
const pathLocale = computed<Locale>(() => (relativePath.value.startsWith('tr/') ? 'tr' : 'en'))
const activeLocale = computed<Locale>(() => props.locale ?? pathLocale.value)
const ui = computed(() => SHARED_UI[activeLocale.value])

const enHref = computed(() => {
  const clean = relativePath.value.replace(/^tr\//, '').replace(/\.md$/, '')
  return clean === 'index' || clean === '' ? withBase('/') : withBase(`/${clean}`)
})

const trHref = computed(() => {
  const clean = relativePath.value.replace(/^tr\//, '').replace(/\.md$/, '')
  return clean === 'index' || clean === '' ? withBase('/tr/') : withBase(`/tr/${clean}`)
})

function onSelect(next: Locale): void {
  rememberLocale(next)
}

onMounted(() => {
  rememberLocale(pathLocale.value)
})

watch(pathLocale, (next) => {
  rememberLocale(next)
})
</script>

<template>
  <div class="lang-switch" role="group" :aria-label="ui.languageLabel">
    <a
      :href="enHref"
      hreflang="en"
      lang="en"
      data-locale-switch="en"
      :class="{ 'is-active': activeLocale === 'en' }"
      :aria-current="activeLocale === 'en' ? 'page' : undefined"
      :aria-label="ui.switchToEnglish"
      @click="onSelect('en')"
    >
      EN
    </a>
    <span class="lang-sep" aria-hidden="true">/</span>
    <a
      :href="trHref"
      hreflang="tr"
      lang="tr"
      data-locale-switch="tr"
      :class="{ 'is-active': activeLocale === 'tr' }"
      :aria-current="activeLocale === 'tr' ? 'page' : undefined"
      :aria-label="ui.switchToTurkish"
      @click="onSelect('tr')"
    >
      TR
    </a>
  </div>
</template>
