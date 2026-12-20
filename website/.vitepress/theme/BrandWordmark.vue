<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { ref } from 'vue'

defineProps<{
  formal: string
  playful: string
}>()

const revealed = ref(false)

function toggle(): void {
  revealed.value = !revealed.value
}
</script>

<template>
  <span
    class="brand-wordmark wordmark"
    :class="{ 'is-revealed': revealed }"
    role="button"
    :aria-pressed="String(revealed)"
    :aria-label="formal"
    tabindex="0"
    @click="toggle"
    @keydown.enter.prevent="toggle"
    @keydown.space.prevent="toggle"
  >
    <span class="wordmark-stack">
      <span class="wordmark-face wordmark-formal" aria-hidden="true">{{ formal }}</span>
      <span class="wordmark-face wordmark-playful" aria-hidden="true">{{ playful }}</span>
    </span>
  </span>
</template>
