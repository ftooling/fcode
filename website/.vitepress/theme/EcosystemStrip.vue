<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed } from 'vue'
import LogoMark from './LogoMark.vue'
import type { Locale } from './locales'
import { ECOSYSTEM } from './locales/site'

const props = defineProps<{ locale: Locale }>()
const copy = computed(() => ECOSYSTEM[props.locale])
</script>

<template>
  <section
    id="ecosystem"
    class="ecosystem"
    data-ecosystem
    :data-locale="locale"
    :aria-label="copy.label"
  >
    <div class="ecosystem-head">
      <p class="kicker">{{ copy.kicker }}</p>
      <p class="ecosystem-label">{{ copy.label }}</p>
      <p class="ecosystem-micro">{{ copy.micro }}</p>
    </div>

    <div class="ecosystem-groups">
      <div class="ecosystem-group">
        <h3 class="mono-label ecosystem-group-title">{{ copy.coreTitle }}</h3>
        <ul class="ecosystem-list">
          <li v-for="logo in copy.core" :key="logo.id" class="ecosystem-item" :data-logo="logo.id">
            <LogoMark :id="logo.id" />
            <span class="ecosystem-name">{{ logo.name }}</span>
          </li>
        </ul>
      </div>

      <div class="ecosystem-group">
        <h3 class="mono-label ecosystem-group-title">{{ copy.infraTitle }}</h3>
        <ul class="ecosystem-list">
          <li v-for="logo in copy.infra" :key="logo.id" class="ecosystem-item" :data-logo="logo.id">
            <LogoMark :id="logo.id" />
            <span class="ecosystem-name">{{ logo.name }}</span>
          </li>
        </ul>
        <p class="ecosystem-note">{{ copy.signpathNote }}</p>
      </div>

      <div class="ecosystem-group">
        <h3 class="mono-label ecosystem-group-title">{{ copy.providersTitle }}</h3>
        <ul class="ecosystem-list">
          <li
            v-for="logo in copy.providers"
            :key="logo.id"
            class="ecosystem-item"
            :data-logo="logo.id"
          >
            <LogoMark :id="logo.id" />
            <span class="ecosystem-name">{{ logo.name }}</span>
          </li>
        </ul>
        <p class="ecosystem-note">{{ copy.providersNote }}</p>
      </div>
    </div>
  </section>
</template>
