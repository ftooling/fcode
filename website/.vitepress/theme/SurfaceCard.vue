<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { withBase } from 'vitepress'
import { docsRoute, type Locale } from './locales'
import type { SurfaceCardCopy } from './locales/site'

const props = defineProps<{
  card: SurfaceCardCopy
  locale: Locale
  previewAria: string
}>()

const active = ref(false)
const frameIndex = ref(0)
const videoReady = ref(false)
const reducedMotion = ref(false)
const saveData = ref(false)
const root = ref<HTMLElement | null>(null)
const videoEl = ref<HTMLVideoElement | null>(null)

let frameTimer: ReturnType<typeof setInterval> | undefined
let motionQuery: MediaQueryList | undefined
let frameCallback: number | undefined
let onMotionChange: (() => void) | undefined

const frameCount = computed(() => (props.card.kind === 'video' ? 1 : props.card.frames.length))
const currentFrame = computed(
  () => props.card.frames[frameIndex.value] ?? props.card.frames[0],
)
const captionLabel = computed(() => {
  if (props.card.kind === 'video' && props.card.video) return props.card.video.label
  return currentFrame.value?.label ?? props.card.name
})
const linkHref = computed(() => withBase(docsRoute(props.locale, props.card.linkPath)))
const ariaLabel = computed(() => props.previewAria.replace('{{name}}', props.card.name))

function canAnimate(): boolean {
  if (typeof window === 'undefined' || reducedMotion.value) return false
  const connection = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection
  saveData.value = connection?.saveData === true
  return !saveData.value
}

function stopFrameTimer(): void {
  if (frameTimer) {
    clearInterval(frameTimer)
    frameTimer = undefined
  }
}

function cancelVideoFrame(): void {
  const video = videoEl.value
  if (frameCallback !== undefined && video && 'cancelVideoFrameCallback' in video) {
    video.cancelVideoFrameCallback(frameCallback)
  }
  frameCallback = undefined
}

function resetPlayback(): void {
  stopFrameTimer()
  cancelVideoFrame()
  frameIndex.value = 0
  videoReady.value = false
  const video = videoEl.value
  if (video) {
    video.pause()
    try {
      video.currentTime = 0
    } catch {
      // The media may not be loaded yet; resetting to 0 is optional.
    }
  }
}

function playVideo(): void {
  const video = videoEl.value
  if (!video || !props.card.video) return
  video.muted = true
  if (video.readyState === 0) video.load()
  const show = () => {
    if (active.value) videoReady.value = true
  }
  const started = video.play()
  if (!started || typeof started.then !== 'function') return
  started
    .then(() => {
      if (!active.value) return
      if ('requestVideoFrameCallback' in video) {
        frameCallback = video.requestVideoFrameCallback(() => show())
      } else {
        show()
      }
    })
    .catch(() => {
      videoReady.value = false
    })
}

function activate(): void {
  if (active.value) return
  active.value = true
  if (!canAnimate()) return
  if (props.card.kind === 'video') {
    playVideo()
    return
  }
  if (frameCount.value <= 1) return
  frameIndex.value = 1 % frameCount.value
  frameTimer = setInterval(() => {
    frameIndex.value = (frameIndex.value + 1) % frameCount.value
  }, 1700)
}

function deactivate(): void {
  if (!active.value) return
  active.value = false
  resetPlayback()
}

function onFocusIn(): void {
  activate()
}

function onFocusOut(event: FocusEvent): void {
  const next = event.relatedTarget as Node | null
  if (!next || !root.value?.contains(next)) deactivate()
}

function onPreviewClick(): void {
  activate()
}

watch(
  () => props.locale,
  () => {
    deactivate()
  },
)

watch(
  () => props.card.id,
  () => {
    deactivate()
  },
)

onMounted(() => {
  motionQuery = window.matchMedia?.('(prefers-reduced-motion: reduce)')
  reducedMotion.value = motionQuery?.matches === true
  onMotionChange = () => {
    reducedMotion.value = motionQuery?.matches === true
    if (reducedMotion.value) {
      deactivate()
    } else if (active.value) {
      resetPlayback()
      active.value = false
      activate()
    }
  }
  motionQuery?.addEventListener('change', onMotionChange)
  const connection = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection
  saveData.value = connection?.saveData === true
})

onBeforeUnmount(() => {
  stopFrameTimer()
  cancelVideoFrame()
  if (motionQuery && onMotionChange) motionQuery.removeEventListener('change', onMotionChange)
})
</script>

<template>
  <article
    ref="root"
    class="surface-card"
    :data-surface-card="card.id"
    :data-surface-active="active ? 'true' : 'false'"
    :data-surface-frame="frameIndex"
    :style="{ '--surface-accent': card.accentHex }"
    @mouseenter="activate"
    @mouseleave="deactivate"
    @focusin="onFocusIn"
    @focusout="onFocusOut"
  >
    <div class="surface-top">
      <div class="surface-title">
        <span class="surface-dot" aria-hidden="true"></span>
        <h3 class="surface-name">{{ card.name }}</h3>
      </div>
      <span class="surface-meta mono-label">{{ card.meta }}</span>
    </div>

    <button
      type="button"
      class="surface-media"
      :aria-label="ariaLabel"
      :title="ariaLabel"
      @click="onPreviewClick"
    >
      <span class="surface-stage">
        <template v-if="card.kind === 'video' && card.video">
          <img
            class="surface-frame surface-still"
            :class="{ 'is-hidden': videoReady }"
            :src="withBase(card.video.still)"
            :alt="card.frames[0]?.alt ?? card.video.alt"
            :width="card.frames[0]?.width ?? 1200"
            :height="card.frames[0]?.height ?? 720"
            loading="lazy"
            decoding="async"
          />
          <video
            ref="videoEl"
            class="surface-frame surface-video"
            :class="{ 'is-ready': videoReady }"
            muted
            loop
            playsinline
            preload="metadata"
            aria-hidden="true"
            tabindex="-1"
          >
            <source :src="withBase(card.video.webm)" type="video/webm" />
            <source :src="withBase(card.video.mp4)" type="video/mp4" />
          </video>
        </template>
        <template v-else>
          <img
            v-for="(frame, index) in card.frames"
            :key="frame.src"
            class="surface-frame"
            :class="{ 'is-active': index === frameIndex }"
            :src="withBase(frame.src)"
            :alt="frame.alt"
            :width="frame.width"
            :height="frame.height"
            loading="lazy"
            decoding="async"
            :aria-hidden="index === frameIndex ? undefined : 'true'"
          />
        </template>
      </span>
      <span class="surface-caption mono-label">
        <span class="surface-caption-text" aria-live="polite">{{ captionLabel }}</span>
        <span v-if="frameCount > 1" class="surface-bars" aria-hidden="true">
          <span
            v-for="(frame, index) in card.frames"
            :key="frame.src"
            class="surface-bar"
            :class="{ 'is-on': index === frameIndex }"
          ></span>
        </span>
      </span>
    </button>

    <p class="surface-role mono-label">{{ card.role }}</p>
    <p class="surface-summary">{{ card.summary }}</p>

    <div class="surface-foot">
      <a class="text-link surface-link" :href="linkHref" target="_self">
        {{ card.linkLabel }}
        <svg class="link-arrow" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
          <path
            d="M3.5 8h8M8.5 4.5 12 8l-3.5 3.5"
            fill="none"
            stroke="currentColor"
            stroke-width="1.4"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      </a>
      <span class="surface-accent mono-label">{{ card.accentName }} {{ card.accentHex }}</span>
    </div>
  </article>
</template>
