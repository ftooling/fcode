<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed } from 'vue'
import SurfaceCard from './SurfaceCard.vue'
import type { Locale } from './locales'
import { SURFACES } from './locales/site'

const props = defineProps<{ locale: Locale }>()
const copy = computed(() => SURFACES[props.locale])
</script>

<template>
  <div class="surface-wrap" data-surfaces :data-locale="locale">
    <div class="surface-grid">
      <SurfaceCard
        v-for="card in copy.cards"
        :key="card.id"
        :card="card"
        :locale="locale"
        :preview-aria="copy.previewAria"
      />
    </div>
    <p class="surface-hint mono-label">{{ copy.hint }}</p>
  </div>
</template>
