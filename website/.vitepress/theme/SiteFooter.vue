<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed } from 'vue'
import { useData, withBase } from 'vitepress'
import BrandWordmark from './BrandWordmark.vue'
import { docsRoute, localeFromRelativePath, type Locale } from './locales'
import { siteChrome } from './locales/site'

const props = defineProps<{ locale?: Locale }>()
const { page } = useData()
const resolvedLocale = computed<Locale>(
  () => props.locale ?? localeFromRelativePath(page.value.relativePath),
)
const copy = computed(() => siteChrome(resolvedLocale.value))
</script>

<template>
  <footer class="site-footer" :data-locale="resolvedLocale">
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
          <p class="footer-tagline">{{ copy.footer.tagline }}</p>
        </div>
        <div class="footer-cols">
          <div class="footer-col">
            <p class="footer-col-title mono-label">{{ copy.footer.headings.docs }}</p>
            <a
              v-for="link in copy.footer.docs"
              :key="link.path"
              :href="withBase(docsRoute(resolvedLocale, link.path))"
            >
              {{ link.label }}
            </a>
          </div>
          <div class="footer-col">
            <p class="footer-col-title mono-label">{{ copy.footer.headings.ecosystem }}</p>
            <template v-for="link in copy.footer.ecosystem" :key="link.href">
              <a v-if="link.targetSelf" :href="link.href" target="_self">{{ link.label }}</a>
              <a v-else :href="link.href" target="_blank" rel="noopener noreferrer">
                {{ link.label }}<span class="sr-only"> ({{ copy.externalLabel }})</span>
              </a>
            </template>
          </div>
          <div class="footer-col">
            <p class="footer-col-title mono-label">{{ copy.footer.headings.project }}</p>
            <template v-for="link in copy.footer.project" :key="link.label">
              <a
                v-if="link.path"
                :href="withBase(docsRoute(resolvedLocale, link.path))"
              >{{ link.label }}</a>
              <a v-else :href="link.href" target="_blank" rel="noopener noreferrer">
                {{ link.label }}<span class="sr-only"> ({{ copy.externalLabel }})</span>
              </a>
            </template>
          </div>
        </div>
      </div>
      <div class="footer-bottom">
        <span>{{ copy.footer.legal }}</span>
        <span>{{ copy.footer.copyright }}</span>
      </div>
    </div>
  </footer>
</template>
