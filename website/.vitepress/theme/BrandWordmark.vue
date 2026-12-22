<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
defineProps<{
  formal: string
  playful: string
}>()
</script>

<template>
  <span class="brand-wordmark wordmark" role="img" :aria-label="formal">
    <span class="wordmark-stack" aria-hidden="true">
      <span class="wordmark-face wordmark-formal">{{ formal }}</span>
      <span class="wordmark-face wordmark-playful">{{ playful }}</span>
    </span>
  </span>
</template>
